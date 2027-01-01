// ABOUTME: The only unsafe code in libvirt-top: a thin adapter over virt-sys.
// ABOUTME: The virt crate cannot read domain stats and frees them wrongly.

use std::collections::HashMap;
use std::ffi::{CStr, c_char};
use std::ptr;

use virt::connect::Connect;
use virt::error::Error as LibvirtError;
use virt::sys;

/// A value from a libvirt typed parameter.
#[derive(Debug, Clone, PartialEq)]
pub enum TypedValue {
    Int(i32),
    UInt(u32),
    Long(i64),
    ULong(u64),
    Bool(bool),
    Double(f64),
    String(String),
}

impl TypedValue {
    /// Read the value as an unsigned 64-bit integer, when it fits.
    pub fn as_u64(&self) -> Option<u64> {
        match self {
            Self::ULong(value) => Some(*value),
            Self::UInt(value) => Some(u64::from(*value)),
            Self::Int(value) if *value >= 0 => Some(*value as u64),
            Self::Long(value) if *value >= 0 => Some(*value as u64),
            _ => None,
        }
    }
}

/// What libvirt says about a domain itself.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DomainInfo {
    /// The id of the domain, when it is running.
    pub id: Option<u32>,
    /// Whether the domain stays defined when it is shut off.
    pub persistent: bool,
    /// The uuid of the domain.
    pub uuid: String,
    /// The state, as libvirt numbers it.
    pub state: u32,
    /// The memory the domain may use, in kibibytes.
    pub max_mem_kib: u64,
    /// The number of virtual CPUs.
    pub nr_virt_cpu: u32,
    /// The CPU time the domain has used, in nanoseconds.
    pub cpu_time_ns: u64,
}

/// One domain's parameters as returned by `virConnectGetAllDomainStats`.
#[derive(Debug, Clone, PartialEq)]
pub struct StatsRecord {
    /// Domain name; empty when libvirt could not report one.
    pub name: String,
    /// What libvirt says about the domain itself.
    pub info: DomainInfo,
    /// The XML of the domain, when libvirt gives it.
    pub xml: Option<String>,
    /// Every typed parameter, keyed by name.
    pub params: HashMap<String, TypedValue>,
}

/// Silence libvirt's default error handler, which writes expected failures to
/// stderr and would corrupt the TUI.
pub fn silence_error_output() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        // SAFETY: the callback is a valid extern "C" function, user_data is
        // null, and libvirt calls the handler only while the process lives.
        unsafe { sys::virSetErrorFunc(ptr::null_mut(), Some(ignore_error)) };
    });
}

/// Ignore one libvirt error; callers see it through their return values.
unsafe extern "C" fn ignore_error(_user_data: *mut std::ffi::c_void, _error: sys::virErrorPtr) {}

/// Frees the stats array with libvirt's own allocator when it drops.
struct StatsGuard(*mut sys::virDomainStatsRecordPtr);
impl Drop for StatsGuard {
    fn drop(&mut self) {
        // SAFETY: the pointer came from virConnectGetAllDomainStats and is
        // freed exactly once, here; nothing else owns it.
        unsafe { sys::virDomainStatsRecordListFree(self.0) };
    }
}

/// Call `virConnectGetAllDomainStats` and copy the result into owned data.
///
/// The `virt` crate cannot do this: its accessor is unimplemented and it frees
/// the records with the wrong allocator, leaking every tick.
///
/// Everything the domain object is asked for is read here, while the records
/// are alive: the uuid, the state, the memory limit and, for a domain with
/// interfaces, the XML.
pub fn all_domain_stats(
    conn: &Connect,
    stats: sys::virDomainStatsTypes,
    flags: sys::virConnectGetAllDomainStatsFlags,
) -> Result<Vec<StatsRecord>, LibvirtError> {
    let mut records: *mut sys::virDomainStatsRecordPtr = ptr::null_mut();
    // SAFETY: the connection is live, records is a valid out pointer and the
    // flags are libvirt constants; the result is checked before use.
    let count =
        unsafe { sys::virConnectGetAllDomainStats(conn.as_ptr(), stats, &mut records, flags) };
    if count < 0 {
        return Err(LibvirtError::last_error());
    }

    let guard = StatsGuard(records);
    let mut out = Vec::with_capacity(count as usize);
    for index in 0..count as isize {
        // SAFETY: index is below count and guard owns the array of pointers.
        let record = unsafe { *guard.0.add(index as usize) };
        if record.is_null() {
            continue;
        }
        // SAFETY: record is a live record from libvirt.
        out.push(unsafe { read_record(record) });
    }
    Ok(out)
}

/// The domain event ids, as libvirt numbers them.
pub const EVENT_DEFINED: u32 = 0;
/// A domain was defined.
pub const EVENT_UNDEFINED: u32 = 1;
/// A domain was started.
pub const EVENT_STARTED: u32 = 2;
/// A domain was suspended.
pub const EVENT_SUSPENDED: u32 = 3;
/// A domain was resumed.
pub const EVENT_RESUMED: u32 = 4;
/// A domain was stopped.
pub const EVENT_STOPPED: u32 = 5;
/// A domain is shutting down.
pub const EVENT_SHUTDOWN: u32 = 6;
/// A domain was suspended by the power management.
pub const EVENT_PMSUSPENDED: u32 = 7;
/// A domain crashed.
pub const EVENT_CRASHED: u32 = 8;

/// What the callback needs to hand an event over.
struct EventContext {
    /// Where the events go.
    sender: crate::events::EventSender,
    /// The host the events come from.
    host: String,
}

/// Cast an event callback to the type `virConnectDomainEventRegisterAny` takes.
///
/// libvirt calls the callback with the signature that belongs to the event id,
/// so only the registration is generic. Function pointers of every signature
/// have the same representation, and every callback below matches its id.
macro_rules! callback {
    ($function:path) => {{
        // SAFETY: see the comment above.
        Some(unsafe {
            std::mem::transmute::<
                *const (),
                unsafe extern "C" fn(sys::virConnectPtr, sys::virDomainPtr, *mut std::ffi::c_void),
            >($function as *const ())
        })
    }};
}

/// Listen for the events of every domain on a connection.
///
/// The callbacks run in the thread that runs libvirt's event loop, so they
/// only hand the event over to a channel.
pub fn register_domain_events(
    conn: &Connect,
    sender: crate::events::EventSender,
    host: String,
) -> Result<(), LibvirtError> {
    // The context lives as long as the registrations, which is until the
    // process ends.
    let context = Box::into_raw(Box::new(EventContext { sender, host }));

    // The lifecycle events are the core of the panel, so a host that refuses
    // them is an error. The others are best effort: an older daemon does not
    // know the newer event ids, and that must not take the source down.
    register(
        conn,
        sys::VIR_DOMAIN_EVENT_ID_LIFECYCLE,
        callback!(lifecycle_callback),
        context,
    )?;
    for (id, function) in [
        (sys::VIR_DOMAIN_EVENT_ID_REBOOT, callback!(reboot_callback)),
        (
            sys::VIR_DOMAIN_EVENT_ID_RTC_CHANGE,
            callback!(rtc_change_callback),
        ),
        (
            sys::VIR_DOMAIN_EVENT_ID_WATCHDOG,
            callback!(watchdog_callback),
        ),
        (
            sys::VIR_DOMAIN_EVENT_ID_IO_ERROR_REASON,
            callback!(io_error_reason_callback),
        ),
        (
            sys::VIR_DOMAIN_EVENT_ID_CONTROL_ERROR,
            callback!(control_error_callback),
        ),
        (
            sys::VIR_DOMAIN_EVENT_ID_GRAPHICS,
            callback!(graphics_callback),
        ),
        (
            sys::VIR_DOMAIN_EVENT_ID_BLOCK_JOB_2,
            callback!(block_job_callback),
        ),
        (
            sys::VIR_DOMAIN_EVENT_ID_DISK_CHANGE,
            callback!(disk_change_callback),
        ),
        (
            sys::VIR_DOMAIN_EVENT_ID_TRAY_CHANGE,
            callback!(tray_change_callback),
        ),
        (
            sys::VIR_DOMAIN_EVENT_ID_PMWAKEUP,
            callback!(pm_wakeup_callback),
        ),
        (
            sys::VIR_DOMAIN_EVENT_ID_PMSUSPEND,
            callback!(pm_suspend_callback),
        ),
        (
            sys::VIR_DOMAIN_EVENT_ID_PMSUSPEND_DISK,
            callback!(pm_suspend_disk_callback),
        ),
        (
            sys::VIR_DOMAIN_EVENT_ID_BALLOON_CHANGE,
            callback!(balloon_change_callback),
        ),
        (
            sys::VIR_DOMAIN_EVENT_ID_DEVICE_ADDED,
            callback!(device_added_callback),
        ),
        (
            sys::VIR_DOMAIN_EVENT_ID_DEVICE_REMOVED,
            callback!(device_removed_callback),
        ),
        (
            sys::VIR_DOMAIN_EVENT_ID_DEVICE_REMOVAL_FAILED,
            callback!(device_removal_failed_callback),
        ),
        (
            sys::VIR_DOMAIN_EVENT_ID_METADATA_CHANGE,
            callback!(metadata_change_callback),
        ),
        (
            sys::VIR_DOMAIN_EVENT_ID_MIGRATION_ITERATION,
            callback!(migration_iteration_callback),
        ),
        (
            sys::VIR_DOMAIN_EVENT_ID_AGENT_LIFECYCLE,
            callback!(agent_lifecycle_callback),
        ),
        (
            sys::VIR_DOMAIN_EVENT_ID_BLOCK_THRESHOLD,
            callback!(block_threshold_callback),
        ),
        (
            sys::VIR_DOMAIN_EVENT_ID_MEMORY_FAILURE,
            callback!(memory_failure_callback),
        ),
        (
            sys::VIR_DOMAIN_EVENT_ID_MEMORY_DEVICE_SIZE_CHANGE,
            callback!(memory_device_size_callback),
        ),
        (
            sys::VIR_DOMAIN_EVENT_ID_NIC_MAC_CHANGE,
            callback!(nic_mac_change_callback),
        ),
    ] {
        let _ = register(conn, id, function, context);
    }
    Ok(())
}

/// Register one event id, with the context its callback gets.
fn register(
    conn: &Connect,
    id: sys::virDomainEventID,
    callback: sys::virConnectDomainEventGenericCallback,
    context: *mut EventContext,
) -> Result<(), LibvirtError> {
    // SAFETY: the connection is live, the callback matches the signature the
    // event id documents, and the context outlives the registration.
    let result = unsafe {
        sys::virConnectDomainEventRegisterAny(
            conn.as_ptr(),
            ptr::null_mut(),
            id as i32,
            callback,
            context as *mut std::ffi::c_void,
            None,
        )
    };
    if result < 0 {
        return Err(LibvirtError::last_error());
    }
    Ok(())
}

/// Hand one event from a callback to the channel.
unsafe fn emit(
    dom: sys::virDomainPtr,
    opaque: *mut std::ffi::c_void,
    kind: &str,
    detail: Option<String>,
) {
    // SAFETY: the opaque pointer is the context the registration was given.
    let context = unsafe { &*(opaque as *const EventContext) };
    let _ = context.sender.send(crate::events::make_event_from_text(
        context.host.clone(),
        domain_name(dom),
        kind.to_string(),
        detail,
    ));
}

/// Text from a libvirt C string, empty when the pointer is null.
unsafe fn text(value: *const c_char) -> String {
    if value.is_null() {
        return String::new();
    }
    // SAFETY: libvirt owns a NUL-terminated string.
    unsafe { CStr::from_ptr(value) }
        .to_string_lossy()
        .into_owned()
}

/// The callback libvirt calls for every lifecycle event.
unsafe extern "C" fn lifecycle_callback(
    _conn: sys::virConnectPtr,
    dom: sys::virDomainPtr,
    event: i32,
    detail: i32,
    opaque: *mut std::ffi::c_void,
) -> i32 {
    // SAFETY: the context is the one the registration was given.
    let context = unsafe { &*(opaque as *const EventContext) };
    let _ = context.sender.send(crate::events::make_event(
        context.host.clone(),
        domain_name(dom),
        event as u32,
        detail,
    ));
    0
}

/// A domain was rebooted.
unsafe extern "C" fn reboot_callback(
    _conn: sys::virConnectPtr,
    dom: sys::virDomainPtr,
    opaque: *mut std::ffi::c_void,
) {
    unsafe { emit(dom, opaque, "reboot", None) }
}

/// The guest asked for a clock change.
unsafe extern "C" fn rtc_change_callback(
    _conn: sys::virConnectPtr,
    dom: sys::virDomainPtr,
    utcoffset: i64,
    opaque: *mut std::ffi::c_void,
) {
    let detail = crate::events::utc_offset(utcoffset);
    unsafe { emit(dom, opaque, "clock", Some(detail)) }
}

/// The guest's watchdog fired.
unsafe extern "C" fn watchdog_callback(
    _conn: sys::virConnectPtr,
    dom: sys::virDomainPtr,
    action: i32,
    opaque: *mut std::ffi::c_void,
) {
    let detail = crate::events::watchdog_action(action).to_string();
    unsafe { emit(dom, opaque, "watchdog", Some(detail)) }
}

/// Reading a disk failed, and libvirt says why.
unsafe extern "C" fn io_error_reason_callback(
    _conn: sys::virConnectPtr,
    dom: sys::virDomainPtr,
    _src_path: *const c_char,
    dev_alias: *const c_char,
    action: i32,
    reason: *const c_char,
    opaque: *mut std::ffi::c_void,
) {
    let alias = unsafe { text(dev_alias) };
    let reason = unsafe { text(reason) };
    let action = crate::events::io_error_action(action);
    let detail = if reason.is_empty() {
        format!("{alias} ({action})")
    } else {
        format!("{alias} ({action}): {reason}")
    };
    unsafe { emit(dom, opaque, "i/o error", Some(detail)) }
}

/// The domain's event loop stopped working.
unsafe extern "C" fn control_error_callback(
    _conn: sys::virConnectPtr,
    dom: sys::virDomainPtr,
    opaque: *mut std::ffi::c_void,
) {
    unsafe { emit(dom, opaque, "control error", None) }
}

/// A graphics connection came or went.
unsafe extern "C" fn graphics_callback(
    _conn: sys::virConnectPtr,
    dom: sys::virDomainPtr,
    phase: i32,
    _local: *const sys::virDomainEventGraphicsAddress,
    _remote: *const sys::virDomainEventGraphicsAddress,
    _auth_scheme: *const c_char,
    _subject: *const sys::virDomainEventGraphicsSubject,
    opaque: *mut std::ffi::c_void,
) {
    let detail = crate::events::graphics_phase(phase).to_string();
    unsafe { emit(dom, opaque, "graphics", Some(detail)) }
}

/// A block job changed state.
unsafe extern "C" fn block_job_callback(
    _conn: sys::virConnectPtr,
    dom: sys::virDomainPtr,
    disk: *const c_char,
    job_type: i32,
    status: i32,
    opaque: *mut std::ffi::c_void,
) {
    let detail = format!(
        "{} {} {}",
        unsafe { text(disk) },
        crate::events::block_job_type(job_type),
        crate::events::block_job_status(status)
    );
    unsafe { emit(dom, opaque, "block job", Some(detail)) }
}

/// The backing file of a disk changed.
unsafe extern "C" fn disk_change_callback(
    _conn: sys::virConnectPtr,
    dom: sys::virDomainPtr,
    _old_src: *const c_char,
    _new_src: *const c_char,
    dev_alias: *const c_char,
    reason: i32,
    opaque: *mut std::ffi::c_void,
) {
    let detail = format!(
        "{} {}",
        unsafe { text(dev_alias) },
        crate::events::disk_change_reason(reason)
    );
    unsafe { emit(dom, opaque, "disk change", Some(detail)) }
}

/// A CD-ROM tray was opened or closed.
unsafe extern "C" fn tray_change_callback(
    _conn: sys::virConnectPtr,
    dom: sys::virDomainPtr,
    dev_alias: *const c_char,
    reason: i32,
    opaque: *mut std::ffi::c_void,
) {
    let detail = format!(
        "{} {}",
        unsafe { text(dev_alias) },
        crate::events::tray_reason(reason)
    );
    unsafe { emit(dom, opaque, "tray", Some(detail)) }
}

/// The guest woke from a power management suspend.
unsafe extern "C" fn pm_wakeup_callback(
    _conn: sys::virConnectPtr,
    dom: sys::virDomainPtr,
    _reason: i32,
    opaque: *mut std::ffi::c_void,
) {
    unsafe { emit(dom, opaque, "resumed", Some("pm".to_string())) }
}

/// The guest was suspended by power management.
unsafe extern "C" fn pm_suspend_callback(
    _conn: sys::virConnectPtr,
    dom: sys::virDomainPtr,
    _reason: i32,
    opaque: *mut std::ffi::c_void,
) {
    unsafe { emit(dom, opaque, "suspended", Some("pm".to_string())) }
}

/// The guest was suspended to disk by power management.
unsafe extern "C" fn pm_suspend_disk_callback(
    _conn: sys::virConnectPtr,
    dom: sys::virDomainPtr,
    _reason: i32,
    opaque: *mut std::ffi::c_void,
) {
    unsafe { emit(dom, opaque, "suspended", Some("pm disk".to_string())) }
}

/// The balloon driver changed the guest's memory.
unsafe extern "C" fn balloon_change_callback(
    _conn: sys::virConnectPtr,
    dom: sys::virDomainPtr,
    actual_kib: u64,
    opaque: *mut std::ffi::c_void,
) {
    let detail = crate::format::bytes(actual_kib.saturating_mul(1024));
    unsafe { emit(dom, opaque, "balloon", Some(detail)) }
}

/// A device was added to a running domain.
unsafe extern "C" fn device_added_callback(
    _conn: sys::virConnectPtr,
    dom: sys::virDomainPtr,
    dev_alias: *const c_char,
    opaque: *mut std::ffi::c_void,
) {
    let detail = unsafe { text(dev_alias) };
    unsafe { emit(dom, opaque, "device added", Some(detail)) }
}

/// A device was removed from a running domain.
unsafe extern "C" fn device_removed_callback(
    _conn: sys::virConnectPtr,
    dom: sys::virDomainPtr,
    dev_alias: *const c_char,
    opaque: *mut std::ffi::c_void,
) {
    let detail = unsafe { text(dev_alias) };
    unsafe { emit(dom, opaque, "device removed", Some(detail)) }
}

/// libvirt failed to remove a device.
unsafe extern "C" fn device_removal_failed_callback(
    _conn: sys::virConnectPtr,
    dom: sys::virDomainPtr,
    dev_alias: *const c_char,
    opaque: *mut std::ffi::c_void,
) {
    let detail = unsafe { text(dev_alias) };
    unsafe { emit(dom, opaque, "removal failed", Some(detail)) }
}

/// The metadata of a domain changed.
unsafe extern "C" fn metadata_change_callback(
    _conn: sys::virConnectPtr,
    dom: sys::virDomainPtr,
    kind: i32,
    namespace: *const c_char,
    opaque: *mut std::ffi::c_void,
) {
    let namespace = unsafe { text(namespace) };
    let kind = crate::events::metadata_kind(kind);
    let detail = if namespace.is_empty() {
        kind.to_string()
    } else {
        format!("{kind} {namespace}")
    };
    unsafe { emit(dom, opaque, "metadata", Some(detail)) }
}

/// One iteration of a migration finished.
unsafe extern "C" fn migration_iteration_callback(
    _conn: sys::virConnectPtr,
    dom: sys::virDomainPtr,
    iteration: i32,
    opaque: *mut std::ffi::c_void,
) {
    let detail = format!("iteration {iteration}");
    unsafe { emit(dom, opaque, "migration", Some(detail)) }
}

/// The guest agent connected or disconnected.
unsafe extern "C" fn agent_lifecycle_callback(
    _conn: sys::virConnectPtr,
    dom: sys::virDomainPtr,
    state: i32,
    reason: i32,
    opaque: *mut std::ffi::c_void,
) {
    let detail = format!(
        "{} ({})",
        crate::events::agent_state(state),
        crate::events::agent_reason(reason)
    );
    unsafe { emit(dom, opaque, "agent", Some(detail)) }
}

/// A disk was written beyond the threshold libvirt watches.
unsafe extern "C" fn block_threshold_callback(
    _conn: sys::virConnectPtr,
    dom: sys::virDomainPtr,
    device: *const c_char,
    _path: *const c_char,
    _threshold: u64,
    excess: u64,
    opaque: *mut std::ffi::c_void,
) {
    let detail = format!(
        "{}: {} over",
        unsafe { text(device) },
        crate::format::bytes(excess)
    );
    unsafe { emit(dom, opaque, "threshold", Some(detail)) }
}

/// The hypervisor reported a memory failure.
unsafe extern "C" fn memory_failure_callback(
    _conn: sys::virConnectPtr,
    dom: sys::virDomainPtr,
    recipient: i32,
    action: i32,
    _flags: u32,
    opaque: *mut std::ffi::c_void,
) {
    let detail = format!(
        "{}: {}",
        crate::events::memory_failure_recipient(recipient),
        crate::events::memory_failure_action(action)
    );
    unsafe { emit(dom, opaque, "memory failure", Some(detail)) }
}

/// A memory device of the guest changed size.
unsafe extern "C" fn memory_device_size_callback(
    _conn: sys::virConnectPtr,
    dom: sys::virDomainPtr,
    alias: *const c_char,
    size: u64,
    opaque: *mut std::ffi::c_void,
) {
    let detail = format!("{}: {}", unsafe { text(alias) }, crate::format::bytes(size));
    unsafe { emit(dom, opaque, "memory device", Some(detail)) }
}

/// The MAC address of a network interface changed.
unsafe extern "C" fn nic_mac_change_callback(
    _conn: sys::virConnectPtr,
    dom: sys::virDomainPtr,
    alias: *const c_char,
    old_mac: *const c_char,
    new_mac: *const c_char,
    opaque: *mut std::ffi::c_void,
) {
    let detail = format!(
        "{}: {} -> {}",
        unsafe { text(alias) },
        unsafe { text(old_mac) },
        unsafe { text(new_mac) }
    );
    unsafe { emit(dom, opaque, "mac change", Some(detail)) }
}

/// The name of a domain, or an empty string.
fn domain_name(domain: sys::virDomainPtr) -> String {
    if domain.is_null() {
        return String::new();
    }
    // SAFETY: the domain pointer is live, so the name is valid.
    let name = unsafe { sys::virDomainGetName(domain) };
    if name.is_null() {
        return String::new();
    }
    // SAFETY: libvirt returns a NUL-terminated name.
    unsafe { CStr::from_ptr(name) }
        .to_string_lossy()
        .into_owned()
}

/// Frees the typed parameters with libvirt's own allocator.
struct TypedParamsGuard(sys::virTypedParameterPtr, i32);

impl Drop for TypedParamsGuard {
    fn drop(&mut self) {
        // SAFETY: the parameters came from libvirt and are freed once, here.
        unsafe { sys::virTypedParamsFree(self.0, self.1) };
    }
}

/// The guest information of a domain, as the guest agent reported it.
///
/// The values come from the guest, so they are only strings here; the caller
/// cleans them before showing them.
pub fn guest_info(domain: sys::virDomainPtr) -> Result<HashMap<String, String>, LibvirtError> {
    let mut params: sys::virTypedParameterPtr = ptr::null_mut();
    let mut nparams: i32 = 0;

    // SAFETY: the domain is live and the parameters are filled in by libvirt.
    let result = unsafe { sys::virDomainGetGuestInfo(domain, 0, &mut params, &mut nparams, 0) };
    if result < 0 {
        return Err(LibvirtError::last_error());
    }
    let guard = TypedParamsGuard(params, nparams);

    let mut out = HashMap::new();
    for index in 0..nparams {
        // SAFETY: the guard owns the array and the index is below its length.
        let param = unsafe { &*guard.0.add(index as usize) };
        // SAFETY: libvirt NUL-terminates the field of every parameter.
        let field = unsafe { CStr::from_ptr(param.field.as_ptr()) }
            .to_string_lossy()
            .into_owned();
        // SAFETY: libvirt filled in the parameter.
        if let Some(text) = unsafe { guest_text(param) } {
            out.insert(field, text);
        }
    }

    Ok(out)
}

/// The value of a guest information parameter as text.
///
/// # Safety
///
/// The active member of the value must follow the type, and a string must be
/// NULL or NUL-terminated, as libvirt fills them in.
unsafe fn guest_text(param: &sys::virTypedParameter) -> Option<String> {
    let value = match param.type_ as sys::virTypedParameterType {
        // SAFETY: the value is an unsigned int, because that is its type.
        sys::VIR_TYPED_PARAM_UINT => return Some(unsafe { param.value.ui }.to_string()),
        // SAFETY: the value is an unsigned long long, because that is its type.
        sys::VIR_TYPED_PARAM_ULLONG => return Some(unsafe { param.value.ul }.to_string()),
        // SAFETY: the value is a string, because that is its type.
        sys::VIR_TYPED_PARAM_STRING => unsafe { param.value.s },
        _ => return None,
    };
    if value.is_null() {
        return None;
    }
    // SAFETY: libvirt owns a NUL-terminated string for the parameter.
    let text = unsafe { CStr::from_ptr(value) }
        .to_string_lossy()
        .into_owned();
    Some(text)
}

/// Set the balloon stats period of a domain, in seconds.
///
/// The domain needs a balloon device, and the connection needs to be
/// read-write, or libvirt refuses.
pub fn set_memory_stats_period(domain: sys::virDomainPtr, period: i32) -> Result<(), LibvirtError> {
    // SAFETY: the domain pointer is live, the period is a plain integer and
    // the flags are zero, which libvirt accepts.
    let result = unsafe { sys::virDomainSetMemoryStatsPeriod(domain, period, 0) };
    if result < 0 {
        return Err(LibvirtError::last_error());
    }
    Ok(())
}

/// Copy a record's name and parameters out of libvirt-owned memory.
///
/// # Safety
///
/// `record` must point at a live record owned by `virConnectGetAllDomainStats`.
unsafe fn read_record(record: sys::virDomainStatsRecordPtr) -> StatsRecord {
    // SAFETY: the record is live, so the domain pointer is valid.
    let domain = unsafe { (*record).dom };
    // SAFETY: libvirt returns a NUL-terminated name that lives as long as
    // the record.
    let name_ptr = unsafe { sys::virDomainGetName(domain) };
    let name = if name_ptr.is_null() {
        String::new()
    } else {
        // SAFETY: libvirt returns a NUL-terminated name that lives as long as
        // the record.
        unsafe { CStr::from_ptr(name_ptr) }
            .to_string_lossy()
            .into_owned()
    };

    let mut params = HashMap::new();
    // SAFETY: the record is live, so params/nparams describe a valid array.
    let nparams = unsafe { (*record).nparams };
    // SAFETY: same array as above.
    let first = unsafe { (*record).params };
    for index in 0..nparams {
        // SAFETY: index is below nparams.
        let param = unsafe { &*first.offset(index as isize) };
        // SAFETY: libvirt NUL-terminates the 80-byte field.
        let field = unsafe { CStr::from_ptr(param.field.as_ptr()) }
            .to_string_lossy()
            .into_owned();
        // SAFETY: the union's active member follows type_; every read below is
        // the matching member.
        let value = match param.type_ as sys::virTypedParameterType {
            sys::VIR_TYPED_PARAM_INT => TypedValue::Int(unsafe { param.value.i }),
            sys::VIR_TYPED_PARAM_UINT => TypedValue::UInt(unsafe { param.value.ui }),
            sys::VIR_TYPED_PARAM_LLONG => TypedValue::Long(unsafe { param.value.l }),
            sys::VIR_TYPED_PARAM_ULLONG => TypedValue::ULong(unsafe { param.value.ul }),
            sys::VIR_TYPED_PARAM_BOOLEAN => TypedValue::Bool(unsafe { param.value.b } != 0),
            sys::VIR_TYPED_PARAM_DOUBLE => TypedValue::Double(unsafe { param.value.d }),
            sys::VIR_TYPED_PARAM_STRING => {
                let string = unsafe { param.value.s };
                if string.is_null() {
                    continue;
                }
                // SAFETY: libvirt owns a NUL-terminated string for the record.
                TypedValue::String(
                    unsafe { CStr::from_ptr(string) }
                        .to_string_lossy()
                        .into_owned(),
                )
            }
            _ => continue,
        };
        params.insert(field, value);
    }

    // SAFETY: the domain is live while the record is.
    let info = unsafe { info_of(domain) };

    // The XML has the MAC addresses of the interfaces, the live state of the
    // guest agent channel and what tells the operating system, which a
    // domain has while it is shut off too.
    // SAFETY: the domain is live while the record is.
    let xml = unsafe { xml_of(domain) };

    StatsRecord {
        name,
        info,
        xml,
        params,
    }
}

/// What libvirt says about a domain itself.
unsafe fn info_of(domain: sys::virDomainPtr) -> DomainInfo {
    let mut info = sys::virDomainInfo {
        state: 0,
        maxMem: 0,
        memory: 0,
        nrVirtCpu: 0,
        cpuTime: 0,
    };
    // SAFETY: the domain is live and info is a valid out parameter.
    let result = unsafe { sys::virDomainGetInfo(domain, &mut info) };
    if result < 0 {
        return DomainInfo::default();
    }

    let id = unsafe { sys::virDomainGetID(domain) };
    // SAFETY: the domain is live, so the call is valid.
    let persistent = unsafe { sys::virDomainIsPersistent(domain) } == 1;

    DomainInfo {
        // libvirt gives -1 for a domain that is not running.
        id: (id > 0 && id != u32::MAX).then_some(id),
        persistent,
        // SAFETY: the domain is live.
        uuid: unsafe { uuid_of(domain) },
        state: u32::from(info.state),
        max_mem_kib: info.maxMem,
        nr_virt_cpu: u32::from(info.nrVirtCpu),
        cpu_time_ns: info.cpuTime,
    }
}

/// The uuid of a domain, as libvirt formats it.
unsafe fn uuid_of(domain: sys::virDomainPtr) -> String {
    let mut buffer = [0u8; sys::VIR_UUID_STRING_BUFLEN as usize];
    // SAFETY: the buffer is VIR_UUID_STRING_BUFLEN bytes, as libvirt wants.
    let result = unsafe { sys::virDomainGetUUIDString(domain, buffer.as_mut_ptr().cast()) };
    if result < 0 {
        return String::new();
    }
    let end = buffer
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(buffer.len());
    String::from_utf8_lossy(&buffer[..end]).into_owned()
}

/// The XML of a domain, or nothing when libvirt does not give it.
unsafe fn xml_of(domain: sys::virDomainPtr) -> Option<String> {
    // SAFETY: the domain is live and the flags are zero, which libvirt
    // accepts.
    let xml = unsafe { sys::virDomainGetXMLDesc(domain, 0) };
    if xml.is_null() {
        return None;
    }
    // SAFETY: libvirt returns a NUL-terminated XML document.
    let text = unsafe { CStr::from_ptr(xml) }
        .to_string_lossy()
        .into_owned();
    // SAFETY: libvirt says the string is freed with free(3), and it is
    // freed once, here.
    unsafe { free(xml.cast()) };
    Some(text)
}

unsafe extern "C" {
    /// The C library's `free`, which the strings of libvirt need.
    fn free(pointer: *mut std::ffi::c_void);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parameter(kind: u32, value: sys::_virTypedParameterValue) -> sys::virTypedParameter {
        sys::virTypedParameter {
            field: [0; 80],
            type_: kind as i32,
            value,
        }
    }

    #[test]
    fn the_numbers_of_the_guest_information_are_read() {
        // libvirt sends the sizes of a filesystem as unsigned long long and
        // the prefix of an address as unsigned int.
        let size = parameter(
            sys::VIR_TYPED_PARAM_ULLONG,
            sys::_virTypedParameterValue { ul: 8_589_934_592 },
        );
        let prefix = parameter(
            sys::VIR_TYPED_PARAM_UINT,
            sys::_virTypedParameterValue { ui: 24 },
        );

        // SAFETY: the active member of each value is the one of its type.
        unsafe {
            assert_eq!(guest_text(&size).as_deref(), Some("8589934592"));
            assert_eq!(guest_text(&prefix).as_deref(), Some("24"));
        }
    }

    #[test]
    fn the_strings_of_the_guest_information_are_read() {
        let name = parameter(
            sys::VIR_TYPED_PARAM_STRING,
            sys::_virTypedParameterValue {
                s: c"eth0".as_ptr().cast_mut(),
            },
        );
        let missing = parameter(
            sys::VIR_TYPED_PARAM_STRING,
            sys::_virTypedParameterValue { s: ptr::null_mut() },
        );

        // SAFETY: the values are NULL or a NUL-terminated string.
        unsafe {
            assert_eq!(guest_text(&name).as_deref(), Some("eth0"));
            assert_eq!(guest_text(&missing), None);
        }
    }
}
