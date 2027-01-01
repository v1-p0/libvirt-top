// ABOUTME: The UI state: panels, selection, sorting, filtering and popups.
// ABOUTME: Key handling lives here so it can be tested without a terminal.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use ratatui::crossterm::event::{
    KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::Rect;

use crate::actions::{Action, Command, Run, STATS_PERIOD};
use crate::config::{Config, parse_key};
use crate::connect::{Connection, Target};
use crate::events::{self, Event};
use crate::guest::{Address, GuestInfo};
use crate::history::History;
use crate::meminfo::MemInfo;
use crate::model::Request;
use crate::sample::{Domain, DomainKind, DomainState, Sample};

/// The panels the user moves between.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Panel {
    Vms,
    Events,
}

impl Panel {
    /// The next panel in the cycle.
    pub fn next(self) -> Self {
        match self {
            Self::Vms => Self::Events,
            Self::Events => Self::Vms,
        }
    }

    /// The previous panel in the cycle.
    pub fn previous(self) -> Self {
        match self {
            Self::Vms => Self::Events,
            Self::Events => Self::Vms,
        }
    }

    /// The name shown in the border of the panel.
    pub fn title(self) -> &'static str {
        match self {
            Self::Vms => "VMs",
            Self::Events => "Events",
        }
    }
}

/// A border between two panels that the user can move.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Divider {
    /// Between the VM list and the panels beside it.
    Columns,
    /// Between the VM list and the charts under it.
    Top,
    /// Between the events panel and the devices table.
    Events,
    /// Between the charts on the left and on the right.
    ChartColumns,
    /// Between the two rows of charts.
    ChartRows,
}

/// The cells of the panels at the dividers.
///
/// A size that is not set is the one the panel picks for its content.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Sizes {
    /// The width of the VM list.
    pub list: Option<u16>,
    /// The height of the VM list and the panels beside it.
    pub top: Option<u16>,
    /// The height of the events panel.
    pub events: Option<u16>,
    /// The width of the charts on the left.
    pub chart_column: Option<u16>,
    /// The height of the first row of charts.
    pub chart_row: Option<u16>,
}

impl Sizes {
    /// The size a divider sets.
    fn at(&mut self, divider: Divider) -> &mut Option<u16> {
        match divider {
            Divider::Columns => &mut self.list,
            Divider::Top => &mut self.top,
            Divider::Events => &mut self.events,
            Divider::ChartColumns => &mut self.chart_column,
            Divider::ChartRows => &mut self.chart_row,
        }
    }
}

/// A divider the mouse is moving.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Drag {
    /// The divider.
    divider: Divider,
    /// The size it set when the button went down.
    size: u16,
    /// The row and the column where the button went down.
    from: (u16, u16),
}

/// The column the VM list is sorted by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortKey {
    Host,
    Name,
    State,
    Vcpus,
    Cpu,
    Memory,
    Disk,
    Net,
}

impl SortKey {
    /// The columns of the VM list, from left to right.
    pub const COLUMNS: [Self; 8] = [
        Self::Host,
        Self::Name,
        Self::State,
        Self::Vcpus,
        Self::Cpu,
        Self::Memory,
        Self::Disk,
        Self::Net,
    ];

    /// The column heading, as shown in the header.
    pub fn heading(self) -> &'static str {
        match self {
            Self::Host => "HOST",
            Self::Name => "NAME",
            Self::State => "STATE",
            Self::Vcpus => "VCPUS",
            Self::Cpu => "CPU%",
            Self::Memory => "MEM",
            Self::Disk => "DISK R/W",
            Self::Net => "NET RX/TX",
        }
    }
}

/// Which way the VM list is sorted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortDirection {
    Ascending,
    Descending,
}

/// The column and direction the VM list is sorted by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sort {
    /// The column.
    pub key: SortKey,
    /// The direction.
    pub direction: SortDirection,
}

impl Sort {
    /// Compare two rows of the VM list by this sort.
    pub fn compare(&self, left: &Entry, right: &Entry) -> Ordering {
        let hosts = left.host.cmp(right.host);
        let (left, right) = (left.domain, right.domain);
        match self.key {
            SortKey::Host => self.directed(hosts),
            SortKey::Name => self.directed(left.name.cmp(&right.name)),
            SortKey::State => self.directed(left.state.as_str().cmp(right.state.as_str())),
            SortKey::Vcpus => self.directed(left.vcpus.cmp(&right.vcpus)),
            SortKey::Cpu => self.compare_optional(left.cpu.percent, right.cpu.percent),
            SortKey::Memory => self.compare_optional(
                left.memory.used_bytes.map(|bytes| bytes as f64),
                right.memory.used_bytes.map(|bytes| bytes as f64),
            ),
            SortKey::Disk => self.compare_optional(left.disk.read_per_s, right.disk.read_per_s),
            SortKey::Net => self.compare_optional(left.net.rx_per_s, right.net.rx_per_s),
        }
    }

    /// An ascending order, turned around for a descending sort.
    fn directed(&self, ordering: Ordering) -> Ordering {
        match self.direction {
            SortDirection::Ascending => ordering,
            SortDirection::Descending => ordering.reverse(),
        }
    }

    /// Compare two optional numbers, with a missing value last in both
    /// directions.
    fn compare_optional(&self, left: Option<f64>, right: Option<f64>) -> Ordering {
        match (left, right) {
            (Some(left), Some(right)) => self.directed(left.total_cmp(&right)),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => Ordering::Equal,
        }
    }
}

/// A domain with the host it is on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Entry<'a> {
    /// The host the domain is on.
    pub host: &'a str,
    /// The domain itself.
    pub domain: &'a Domain,
}

/// What is drawn on top of the UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Popup {
    /// The help popup.
    Help,
    /// The commands of the selected domain, to pick one from.
    Commands {
        /// The host the domain is on.
        host: String,
        /// The domain, so the popup never acts on another one.
        uuid: String,
    },
    /// A question before an action runs.
    Confirm {
        /// The action that will run.
        action: Action,
        /// The host the domain is on.
        host: String,
        /// The domain it runs on.
        domain: String,
    },
    /// The ways to connect to a domain, to pick one from.
    Connect {
        /// The host the domain is on.
        host: String,
        /// The domain to connect to.
        domain: String,
        /// The ways to connect to it.
        targets: Vec<Target>,
        /// The one the user is on.
        selected: usize,
    },
    /// Why a connection to a domain did not work.
    ConnectFailed {
        /// The domain the user wanted to connect to.
        domain: String,
        /// What went wrong.
        reason: String,
    },
    /// The XML of a domain, with all its numbers.
    Inspect {
        /// The connection the domain is on.
        host: String,
        /// The domain the XML belongs to.
        domain: String,
        /// Its XML.
        xml: String,
    },
}

/// The last meminfo read that failed for one domain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeminfoFailure {
    /// What the read said, so the same failure is not logged twice.
    pub reason: String,
    /// When it was logged, so a lasting failure is logged again now and then.
    pub logged: Instant,
}

type DomainKey = (String, String);

/// The state of the UI, without any drawing.
#[derive(Debug, Clone)]
pub struct App {
    /// The newest sample of every host.
    pub samples: Vec<Sample>,
    /// The panel the keyboard acts on.
    pub panel: Panel,
    /// The selected row of the VM list.
    pub selected: usize,
    /// How many rows of the VM list fit on the screen.
    pub visible_rows: usize,
    /// How the VM list is sorted.
    pub sort: Option<Sort>,
    /// The filter that is applied to the VM list.
    pub filter: String,
    /// The filter that is being typed, while the filter bar is open.
    pub filter_input: Option<String>,
    /// The most rows the events panel takes, set with `-` and `=`.
    pub events_height: u16,
    /// The widths the list measured for its first five columns, from the
    /// headings and the VMs of the last frame.
    pub list_widths: [u16; 5],
    /// The sizes the user gave the panels.
    pub sizes: Sizes,
    /// The sizes the panels had in the last frame, which a change starts from.
    pub drawn_sizes: Sizes,
    /// The divider the mouse is moving, if any.
    pub drag: Option<Drag>,
    /// The rows the devices table needed in the last frame.
    pub devices_rows: u16,
    /// Whether the events panel is shown.
    pub events_visible: bool,
    /// The popup on top of the UI, if any.
    pub popup: Option<Popup>,
    /// Where the popup was drawn in the last frame, for the mouse.
    pub popup_area: Option<Rect>,
    /// How far the inspect popup is scrolled.
    pub inspect_scroll: usize,
    /// What the guest agent said about the inspected domain.
    pub guest: Option<GuestInfo>,
    /// The /proc/meminfo of the inspected domain.
    pub meminfo: Option<MemInfo>,
    /// The /proc/meminfo of every domain libvirt-top has read, by connection and UUID.
    ///
    /// The numbers outlive the popup, which is closed again.
    pub meminfos: HashMap<DomainKey, MemInfo>,
    /// The addresses the agent of each domain reported, by connection and UUID.
    pub addresses: HashMap<DomainKey, Vec<Address>>,
    /// When each domain's addresses were last asked for.
    pub addresses_asked: HashMap<DomainKey, Instant>,
    /// The last address read that failed for each domain, by connection and name, so a
    /// failure that lasts is not logged on every tick.
    pub addresses_errors: HashMap<DomainKey, String>,
    /// Whether inspecting a domain also asks for its /proc/meminfo.
    pub guest_meminfo_enabled: bool,
    /// When each domain's /proc/meminfo was last asked for.
    pub meminfo_asked: HashMap<DomainKey, Instant>,
    /// The last meminfo read that failed for each domain, by connection and name, so a
    /// failure that lasts is not logged on every tick.
    pub meminfo_errors: HashMap<DomainKey, MeminfoFailure>,
    /// How long a domain's /proc/meminfo is used before it is asked for again.
    pub meminfo_interval: Duration,
    /// The samples of the last ticks of every host, for the charts.
    pub histories: HashMap<String, History>,
    /// The events of the host, newest first.
    pub events: Vec<Event>,
    /// The text the events are filtered by.
    pub event_search: String,
    /// The search that is being typed, while the search bar is open.
    pub event_search_input: Option<String>,
    /// The command the user is on in the commands popup.
    pub selected_command: usize,
    /// An action the user confirmed, waiting to be sent to the sampler.
    pub pending_action: Option<(Action, String, String)>,
    /// A connection the user picked, waiting to be opened.
    pub pending_connection: Option<Connection>,
    /// The requests the UI wants the sampler to do.
    pub pending_requests: Vec<Request>,
    /// Set when the user asked libvirt-top to stop.
    pub quit: bool,
    /// Whether the connection can run lifecycle commands.
    pub read_write: bool,
    /// Whether the mouse is captured.
    pub mouse: bool,
    /// Set when the screen should be redrawn from scratch.
    pub redraw: bool,
}

/// The most rows the events panel takes until the user changes it.
const DEFAULT_EVENTS_HEIGHT: u16 = 7;

/// The largest the events panel may become.
const MAX_EVENTS_HEIGHT: u16 = 20;

/// How many events libvirt-top keeps.
const MAX_EVENTS: usize = 200;

/// How long a meminfo failure that keeps repeating is logged again after.
const MEMINFO_ERROR_REPEAT: Duration = Duration::from_secs(300);

impl App {
    /// A fresh UI, with the events panel open but empty.
    pub fn new(read_write: bool) -> Self {
        Self {
            samples: Vec::new(),
            panel: Panel::Vms,
            selected: 0,
            visible_rows: 10,
            sort: None,
            filter: String::new(),
            filter_input: None,
            events_height: DEFAULT_EVENTS_HEIGHT,
            list_widths: [6, 13, 7, 5, 6],
            sizes: Sizes::default(),
            drawn_sizes: Sizes::default(),
            drag: None,
            devices_rows: 0,
            events_visible: true,
            popup: None,
            popup_area: None,
            inspect_scroll: 0,
            guest: None,
            meminfo: None,
            meminfos: HashMap::new(),
            addresses: HashMap::new(),
            addresses_asked: HashMap::new(),
            addresses_errors: HashMap::new(),
            guest_meminfo_enabled: false,
            meminfo_asked: HashMap::new(),
            meminfo_errors: HashMap::new(),
            meminfo_interval: Duration::from_secs(10),
            histories: HashMap::new(),
            events: Vec::new(),
            event_search: String::new(),
            event_search_input: None,
            selected_command: 0,
            pending_action: None,
            pending_connection: None,
            pending_requests: Vec::new(),
            quit: false,
            read_write,
            mouse: true,
            redraw: false,
        }
    }

    /// Take a new sample, keeping the selection on the same domain.
    pub fn apply_sample(&mut self, sample: Sample) {
        let previous = self
            .selected_entry()
            .map(|entry| (entry.host.to_string(), entry.domain.uuid.clone()));
        let host = sample.host.uri.clone();

        self.histories
            .entry(host.clone())
            .or_default()
            .push(sample.clone());
        match self
            .samples
            .iter_mut()
            .find(|existing| existing.host.uri == host)
        {
            Some(existing) => *existing = sample,
            None => self.samples.push(sample),
        }

        if let Some((host, uuid)) = previous
            && let Some(index) = self
                .visible_domains()
                .iter()
                .position(|entry| entry.host == host && entry.domain.uuid == uuid)
        {
            self.selected = index;
        }
        self.clamp_selection();
        self.clamp_command();
        self.close_stale_commands();
        // A sample keeps the selection, not the row: a domain that comes and
        // goes moves the row under the selection. The addresses go stale
        // while the selection stays put, so they are asked for again on every
        // sample, not only when the row changes.
        self.request_addresses_for_selection();
    }

    /// The history of one host, for the charts.
    pub fn history_for(&self, host: &str) -> &History {
        static EMPTY: OnceLock<History> = OnceLock::new();
        self.histories
            .get(host)
            .unwrap_or_else(|| EMPTY.get_or_init(History::default))
    }

    /// The domains the VM list shows, filtered and sorted.
    pub fn visible_domains(&self) -> Vec<Entry<'_>> {
        let mut entries: Vec<Entry> = Vec::new();
        for sample in &self.samples {
            for domain in &sample.domains {
                entries.push(Entry {
                    host: &sample.host.uri,
                    domain,
                });
            }
        }

        if !self.filter.is_empty() {
            let needle = self.filter.to_lowercase();
            entries.retain(|entry| entry.domain.name.to_lowercase().contains(&needle));
        }

        if let Some(sort) = self.sort {
            entries.sort_by(|left, right| sort.compare(left, right));
        }

        entries
    }

    /// The domain the user is on, if there is one.
    pub fn selected_entry(&self) -> Option<Entry<'_>> {
        self.visible_domains().get(self.selected).copied()
    }

    /// The domain the user is on, if there is one.
    pub fn selected_domain(&self) -> Option<&Domain> {
        self.selected_entry().map(|entry| entry.domain)
    }

    /// The sample of the host the user is on.
    pub fn selected_sample(&self) -> Option<&Sample> {
        let entry = self.selected_entry()?;
        self.samples
            .iter()
            .find(|sample| sample.host.uri == entry.host)
    }

    /// The name of the selected domain, for the panels that need it.
    pub fn selected_name(&self) -> Option<String> {
        self.selected_domain().map(|domain| domain.name.clone())
    }

    /// Add an event, newest first.
    pub fn apply_event(&mut self, event: Event) {
        self.events.insert(0, event);
        if self.events.len() > MAX_EVENTS {
            self.events.pop();
        }
    }

    /// Whether the events panel is drawn: it is open and has an event to
    /// show. An empty panel only takes rows from the devices table. A search
    /// that matches nothing keeps it, so the search stays on the screen.
    pub fn events_shown(&self) -> bool {
        self.events_visible && !self.events.is_empty()
    }

    /// The lines the events panel shows: an event a line, or one line that
    /// says no event matches the search. None while the panel is not drawn.
    pub fn events_lines(&self) -> u16 {
        if self.events_shown() {
            self.visible_events().len().clamp(1, u16::MAX as usize) as u16
        } else {
            0
        }
    }

    /// The events the panel shows, filtered by the search.
    pub fn visible_events(&self) -> Vec<&Event> {
        if self.event_search.is_empty() {
            return self.events.iter().collect();
        }
        let needle = self.event_search.to_lowercase();
        self.events
            .iter()
            .filter(|event| {
                event.host.to_lowercase().contains(&needle)
                    || event.domain.to_lowercase().contains(&needle)
                    || event.kind.to_lowercase().contains(&needle)
                    || event
                        .detail
                        .as_deref()
                        .is_some_and(|detail| detail.to_lowercase().contains(&needle))
            })
            .collect()
    }

    /// The commands the popup offers for the selected domain.
    pub fn commands(&self) -> Vec<Command> {
        let mut commands = Vec::new();
        let Some(entry) = self.selected_entry() else {
            return commands;
        };
        let domain = entry.domain;
        let disabled = if self.read_write {
            None
        } else {
            Some("needs --rw".to_string())
        };

        // First, so the command the popup starts on does not change the VM.
        if can_connect(domain.state) {
            commands.push(Command {
                label: "connect".to_string(),
                run: Run::Connect,
                disabled: disabled.clone(),
            });
        }
        commands.push(Command {
            label: "inspect".to_string(),
            run: Run::Inspect,
            disabled: None,
        });

        let mut add = |action: Action| {
            commands.push(Command {
                label: action.name(),
                run: Run::Action(action),
                disabled: disabled.clone(),
            });
        };

        match domain.state {
            // A domain that is not running can be started.
            DomainState::Shutoff | DomainState::Crashed | DomainState::Unknown => {
                add(Action::Start);
            }
            // A running domain can be shut down, rebooted or suspended.
            DomainState::Running => {
                add(Action::Shutdown);
                add(Action::Reboot);
                add(Action::Suspend);
            }
            // A paused domain cannot do anything until it runs again.
            DomainState::Paused | DomainState::Suspended => add(Action::Resume),
            // A domain that is blocked or on its way down is left alone.
            DomainState::Blocked | DomainState::ShuttingDown => {}
        }
        if domain.balloon.present {
            add(Action::SetStatsPeriod(STATS_PERIOD));
        }

        commands
    }

    /// The action the user confirmed, if there is one.
    pub fn take_pending_action(&mut self) -> Option<(Action, String, String)> {
        self.pending_action.take()
    }

    /// The request the UI wants the sampler to do, if there is one.
    pub fn take_pending_request(&mut self) -> Option<Request> {
        if let Some((action, host, domain)) = self.pending_action.take() {
            return Some(Request::Action {
                action,
                host,
                domain,
            });
        }
        if !self.pending_requests.is_empty() {
            return Some(self.pending_requests.remove(0));
        }
        None
    }

    /// The connection the user picked, if there is one.
    pub fn take_pending_connection(&mut self) -> Option<Connection> {
        self.pending_connection.take()
    }

    /// Ask for everything the inspect popup shows about the selected domain.
    fn request_inspect(&mut self) {
        let Some(entry) = self.selected_entry() else {
            return;
        };
        let host = entry.host.to_string();
        let domain = entry.domain.name.clone();
        let uuid = entry.domain.uuid.clone();
        // A container has no guest agent to ask.
        let is_vm = entry.domain.kind == DomainKind::Vm;
        self.pending_requests.push(Request::Xml {
            host: host.clone(),
            domain: domain.clone(),
        });
        if self.read_write && is_vm {
            self.pending_requests.push(Request::Guest {
                host: host.clone(),
                domain: domain.clone(),
            });
            if self.guest_meminfo_enabled {
                self.request_meminfo(&host, &uuid, &domain);
            }
        }
    }

    /// Open the popup with the commands of the selected domain.
    pub fn open_commands(&mut self) {
        let Some(entry) = self.selected_entry() else {
            return;
        };
        self.popup = Some(Popup::Commands {
            host: entry.host.to_string(),
            uuid: entry.domain.uuid.clone(),
        });
        self.selected_command = 0;
    }

    /// Close the commands popup when its domain is not the selected one.
    ///
    /// A domain that goes away moves the selection to another one, which the
    /// commands must not run on.
    fn close_stale_commands(&mut self) {
        let Some(Popup::Commands { host, uuid }) = &self.popup else {
            return;
        };
        let same = self
            .selected_entry()
            .is_some_and(|entry| entry.host == host && entry.domain.uuid == *uuid);
        if !same {
            self.popup = None;
        }
    }

    /// Handle a key while the commands popup is open.
    fn on_commands_key(&mut self, key: KeyEvent, config: &Config) {
        if key.code == KeyCode::Down || matches(key, &config.keymap.down) {
            self.select_next_command();
        } else if key.code == KeyCode::Up || matches(key, &config.keymap.up) {
            self.select_previous_command();
        } else if key.code == KeyCode::Enter {
            self.run_selected_command();
        } else if key.code == KeyCode::Esc {
            self.popup = None;
        } else if matches(key, &config.keymap.connect) {
            self.popup = None;
            self.request_targets();
        } else if matches(key, &config.keymap.inspect) {
            self.popup = None;
            self.request_inspect();
        }
    }

    /// Ask what the selected domain offers to connect to.
    fn request_targets(&mut self) {
        let Some(entry) = self.selected_entry() else {
            return;
        };
        let request = Request::Targets {
            host: entry.host.to_string(),
            domain: entry.domain.name.clone(),
        };
        if !can_connect(entry.domain.state) {
            self.log_command_refused("it is not running");
        } else if !self.read_write {
            // The screen and the console give control of the guest.
            self.log_command_refused("needs --rw");
        } else {
            self.pending_requests.push(request);
        }
    }

    /// Let the user pick one of the ways to connect to a domain.
    ///
    /// A single way is taken at once.
    pub fn show_targets(&mut self, host: String, domain: String, mut targets: Vec<Target>) {
        match targets.len() {
            0 => self.connect_failed(
                &host,
                domain,
                "no VNC or SPICE port and no console to connect to".to_string(),
            ),
            1 => {
                self.pending_connection = Some(Connection {
                    host,
                    domain,
                    target: targets.remove(0),
                });
            }
            _ => {
                self.popup = Some(Popup::Connect {
                    host,
                    domain,
                    targets,
                    selected: 0,
                });
            }
        }
    }

    /// Say why a connection to a domain did not work.
    ///
    /// The events panel cuts a long reason, so a popup shows it whole. A
    /// viewer can fail long after it was started, so a popup that is open
    /// stays.
    pub fn connect_failed(&mut self, host: &str, domain: String, reason: String) {
        self.apply_event(events::error_event(
            host,
            &domain,
            &reason,
            events::now_ms(),
        ));
        if self.popup.is_none() {
            self.popup = Some(Popup::ConnectFailed { domain, reason });
        }
    }

    /// Open one of the ways of the connect popup, and close the popup.
    pub fn pick_target(&mut self, index: usize) {
        if let Some(Popup::Connect {
            host,
            domain,
            targets,
            ..
        }) = self.popup.take()
        {
            self.pending_connection = targets.into_iter().nth(index).map(|target| Connection {
                host,
                domain,
                target,
            });
        }
    }

    /// Run the action the confirm popup asks about, and close the popup.
    pub fn confirm_action(&mut self) {
        if let Some(Popup::Confirm {
            action,
            host,
            domain,
        }) = self.popup.take()
        {
            self.pending_action = Some((action, host, domain));
        }
    }

    /// Handle a key while the connect popup is open.
    fn on_connect_key(&mut self, key: KeyEvent, config: &Config) {
        let Some(Popup::Connect {
            targets, selected, ..
        }) = &mut self.popup
        else {
            return;
        };
        if key.code == KeyCode::Down || matches(key, &config.keymap.down) {
            *selected = (*selected + 1).min(targets.len().saturating_sub(1));
        } else if key.code == KeyCode::Up || matches(key, &config.keymap.up) {
            *selected = selected.saturating_sub(1);
        } else if key.code == KeyCode::Enter {
            let selected = *selected;
            self.pick_target(selected);
        } else if key.code == KeyCode::Esc {
            self.popup = None;
        }
    }

    /// Show the XML of a domain in the inspect popup.
    pub fn show_inspect(&mut self, host: String, domain: String, xml: String) {
        self.inspect_scroll = 0;
        // The guest information of another VM does not belong here.
        self.guest = None;
        self.meminfo = None;
        self.popup = Some(Popup::Inspect { host, domain, xml });
    }

    /// What the guest agent said about the inspected domain.
    ///
    /// Only the guest of the domain that is being inspected is shown.
    pub fn show_guest(&mut self, host: &str, domain: String, guest: GuestInfo) {
        if self.inspecting(host, &domain) {
            self.guest = Some(guest);
        }
    }

    fn inspecting(&self, host: &str, domain: &str) -> bool {
        matches!(&self.popup, Some(Popup::Inspect { host: shown_host, domain: shown, .. }) if shown_host == host && shown == domain)
    }

    /// The /proc/meminfo of the inspected domain.
    ///
    /// The numbers are kept for their domain even when the popup closes.
    /// The connection and UUID identify the domain in the list.
    pub fn show_meminfo(&mut self, host: &str, uuid: String, domain: String, meminfo: MemInfo) {
        if self.inspecting(host, &domain) {
            self.meminfo = Some(meminfo.clone());
        }
        self.meminfos.insert((host.to_string(), uuid), meminfo);
        // A read that works forgets the last failure.
        self.meminfo_errors.remove(&(host.to_string(), domain));
    }

    /// Note that a domain's /proc/meminfo could not be read, and log it in
    /// the events panel.
    ///
    /// The column is read every few seconds, so a failure that stays the
    /// same is logged once, and again after a while so it is still visible
    /// when the panel has scrolled past it.
    pub fn log_meminfo_error(&mut self, host: &str, domain: &str, reason: &str) {
        let now = Instant::now();
        let key = (host.to_string(), domain.to_string());
        let old_news = self.meminfo_error_is_old_news(&key, reason, now);
        self.remember_meminfo_error(key, reason, now);
        if old_news {
            return;
        }
        let event = events::error_event(host, domain, reason, events::now_ms());
        self.apply_event(event);
    }

    /// Whether a failure was already logged, the same way, not long ago.
    fn meminfo_error_is_old_news(&self, key: &DomainKey, reason: &str, now: Instant) -> bool {
        self.meminfo_errors.get(key).is_some_and(|failure| {
            failure.reason == reason && now.duration_since(failure.logged) < MEMINFO_ERROR_REPEAT
        })
    }

    /// Record a failure, so the next one can be told apart from it.
    fn remember_meminfo_error(&mut self, key: DomainKey, reason: &str, now: Instant) {
        self.meminfo_errors.insert(
            key,
            MeminfoFailure {
                reason: reason.to_string(),
                logged: now,
            },
        );
    }

    /// The /proc/meminfo of a domain, once libvirt-top has read it.
    pub fn meminfo(&self, host: &str, uuid: &str) -> Option<&MemInfo> {
        self.meminfos.get(&(host.to_string(), uuid.to_string()))
    }

    /// The addresses the agent of a domain reported.
    pub fn addresses(&self, host: &str, uuid: &str) -> Option<&[Address]> {
        self.addresses
            .get(&(host.to_string(), uuid.to_string()))
            .map(Vec::as_slice)
    }

    /// Keep the addresses the agent of a domain reported.
    pub fn show_addresses(
        &mut self,
        host: &str,
        domain: &str,
        uuid: String,
        addresses: Vec<Address>,
    ) {
        self.addresses_read(host, domain);
        self.addresses.insert((host.to_string(), uuid), addresses);
    }

    /// Keep the reason a read of the addresses failed.
    ///
    /// The IP of an interface is a nicety, so a failure is not an error of
    /// the VM: it is logged once in the events panel, with what the agent
    /// said, and the row keeps its MAC.
    pub fn address_failure(&mut self, host: &str, domain: String, error: String) {
        let key = (host.to_string(), domain.clone());
        if self.addresses_errors.get(&key) == Some(&error) {
            return;
        }
        self.apply_event(crate::events::error_event(
            host,
            &domain,
            &format!("no interface addresses: {error}"),
            crate::events::now_ms(),
        ));
        self.addresses_errors.insert(key, error);
    }

    /// Forget that reading the addresses of a domain failed.
    pub fn addresses_read(&mut self, host: &str, domain: &str) {
        self.addresses_errors
            .remove(&(host.to_string(), domain.to_string()));
    }

    /// Ask for the addresses of the selected domain, when they are old.
    ///
    /// The devices panel shows the IP of the interfaces, so the addresses
    /// follow the selection the way its memory does. A read-only connection
    /// asks too: the host reads them from its leases rather than the agent.
    fn request_addresses_for_selection(&mut self) {
        let Some(entry) = self.selected_entry() else {
            return;
        };
        if entry.domain.state != DomainState::Running {
            return;
        }
        let uuid = entry.domain.uuid.clone();
        let host = entry.host.to_string();
        let domain = entry.domain.name.clone();
        let key = (host.clone(), uuid.clone());
        if self
            .addresses_asked
            .get(&key)
            .is_some_and(|asked| asked.elapsed() < self.meminfo_interval)
        {
            return;
        }
        self.addresses_asked.insert(key, Instant::now());
        self.pending_requests
            .push(Request::Interfaces { host, domain, uuid });
    }

    /// Ask for the /proc/meminfo of the inspected domain.
    ///
    /// The popup shows it, so it is asked for even when it was asked for a
    /// moment ago.
    /// Ask for the /proc/meminfo of one domain.
    fn request_meminfo(&mut self, host: &str, uuid: &str, xml_name: &str) {
        self.meminfo_asked
            .insert((host.to_string(), uuid.to_string()), Instant::now());
        self.pending_requests.push(Request::MemInfo {
            host: host.to_string(),
            domain: xml_name.to_string(),
            uuid: uuid.to_string(),
            xml_name: xml_name.to_string(),
        });
    }

    /// Ask for the /proc/meminfo of the VMs on the screen whose numbers are
    /// old enough, so the devices panel has them without inspecting a VM.
    ///
    /// The rows are passed in because `App` only learns its row count while
    /// it is drawn, which is after this is asked.
    pub fn request_meminfo_for_screen(&mut self, rows: usize) {
        if !self.guest_meminfo_enabled || !self.read_write {
            return;
        }
        let due: Vec<(String, String, String)> = self
            .visible_domains()
            .iter()
            .skip(self.vm_offset())
            .take(rows)
            .filter(|entry| entry.domain.state == DomainState::Running)
            .filter(|entry| entry.domain.kind == DomainKind::Vm)
            .filter(|entry| {
                self.meminfo_asked
                    .get(&(entry.host.to_string(), entry.domain.uuid.clone()))
                    .is_none_or(|asked| asked.elapsed() >= self.meminfo_interval)
            })
            .map(|entry| {
                (
                    entry.host.to_string(),
                    entry.domain.uuid.clone(),
                    entry.domain.name.clone(),
                )
            })
            .collect();
        for (host, uuid, xml_name) in due {
            self.request_meminfo(&host, &uuid, &xml_name);
        }
    }

    /// A hint about the memory of the selected domain, when something is
    /// missing that the user can fix.
    pub fn memory_hint(&self) -> Option<String> {
        let domain = self.selected_domain()?;
        // The memory of a container is known without a balloon.
        if domain.kind == DomainKind::Container {
            return None;
        }
        if !domain.balloon.present {
            return Some(format!(
                "{}: no balloon driver, the guest's memory use is unknown",
                domain.name
            ));
        }
        if !domain.balloon.stats_period_set {
            return Some(format!(
                "{}: balloon without a stats period, the guest's real memory use is unknown",
                domain.name
            ));
        }
        None
    }

    /// The first row of the VM list that is on the screen.
    ///
    /// The list scrolls when the selection is below the last row that fits.
    pub fn vm_offset(&self) -> usize {
        if self.visible_rows == 0 || self.selected < self.visible_rows {
            return 0;
        }
        self.selected - self.visible_rows + 1
    }

    /// Select a row of the VM list.
    pub fn select_row(&mut self, index: usize) {
        let count = self.visible_domains().len();
        if count == 0 {
            self.selected = 0;
            return;
        }
        self.selected = index.min(count - 1);
        // The devices panel follows the selection, so do its addresses.
        self.request_addresses_for_selection();
    }

    /// Select a command of the commands popup.
    pub fn select_command(&mut self, index: usize) {
        let count = self.commands().len();
        if count == 0 {
            self.selected_command = 0;
            return;
        }
        self.selected_command = index.min(count - 1);
    }

    /// Select the next command of the commands popup.
    pub fn select_next_command(&mut self) {
        let count = self.commands().len();
        if count > 0 {
            self.selected_command = (self.selected_command + 1).min(count - 1);
        }
    }

    /// Select the previous command of the commands popup.
    pub fn select_previous_command(&mut self) {
        self.selected_command = self.selected_command.saturating_sub(1);
    }

    /// Select the next row.
    pub fn select_next(&mut self) {
        let count = self.visible_domains().len();
        if count > 0 {
            self.selected = (self.selected + 1).min(count - 1);
        }
    }

    /// Select the previous row.
    pub fn select_previous(&mut self) {
        self.selected = self.selected.saturating_sub(1);
    }

    /// Handle one key press.
    pub fn on_key(&mut self, key: KeyEvent, config: &Config) {
        // Ctrl+C always leaves libvirt-top.
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            self.quit = true;
            return;
        }

        if self.filter_input.is_some() {
            self.on_filter_key(key);
            return;
        }

        if self.event_search_input.is_some() {
            self.on_search_key(key);
            return;
        }

        if let Some(Popup::Inspect { xml, .. }) = self.popup.clone() {
            match key.code {
                KeyCode::Char('j') | KeyCode::Down => self.inspect_scroll += 1,
                KeyCode::Char('k') | KeyCode::Up => {
                    self.inspect_scroll = self.inspect_scroll.saturating_sub(1)
                }
                KeyCode::PageDown => self.inspect_scroll += 10,
                KeyCode::PageUp => self.inspect_scroll = self.inspect_scroll.saturating_sub(10),
                KeyCode::Home => self.inspect_scroll = 0,
                KeyCode::Esc => self.popup = None,
                _ => {}
            }
            let _ = xml;
            return;
        }

        if matches!(self.popup, Some(Popup::Confirm { .. })) {
            if matches(key, &config.keymap.confirm) {
                self.confirm_action();
            } else if key.code == KeyCode::Esc || key.code == KeyCode::Char('n') {
                self.popup = None;
            }
            return;
        }

        if matches!(self.popup, Some(Popup::Commands { .. })) {
            self.on_commands_key(key, config);
            return;
        }

        if matches!(self.popup, Some(Popup::Connect { .. })) {
            self.on_connect_key(key, config);
            return;
        }

        if self.popup.is_some() {
            if matches(key, &config.keymap.quit) {
                self.quit = true;
            } else if key.code == KeyCode::Esc || matches(key, &config.keymap.help) {
                self.popup = None;
            }
            return;
        }

        if matches(key, &config.keymap.quit) {
            self.quit = true;
        } else if matches(key, &config.keymap.help) {
            self.popup = Some(Popup::Help);
        } else if matches(key, &config.keymap.filter) {
            self.filter_input = Some(String::new());
        } else if matches(key, &config.keymap.inspect) {
            self.request_inspect();
        } else if matches(key, &config.keymap.connect) {
            self.request_targets();
        } else if matches(key, &config.keymap.event_search) {
            self.event_search_input = Some(String::new());
        } else if key.code == KeyCode::Enter {
            self.open_commands();
        } else if matches(key, &config.keymap.next_panel) {
            self.panel = self.panel.next();
        } else if matches(key, &config.keymap.previous_panel) {
            self.panel = self.panel.previous();
        } else if matches(key, &config.keymap.toggle_events) {
            self.events_visible = !self.events_visible;
        } else if matches(key, &config.keymap.grow_events) {
            self.events_height = (self.events_height + 1).min(MAX_EVENTS_HEIGHT);
            // A height set with the mouse is changed too.
            if self.sizes.events.is_some() {
                self.resize(Divider::Events, 1);
            }
        } else if matches(key, &config.keymap.shrink_events) {
            self.events_height = self.events_height.saturating_sub(1).max(1);
            if self.sizes.events.is_some() {
                self.resize(Divider::Events, -1);
            }
        } else if matches(key, &config.keymap.widen_list) {
            self.resize(Divider::Columns, 2);
        } else if matches(key, &config.keymap.narrow_list) {
            self.resize(Divider::Columns, -2);
        } else if matches(key, &config.keymap.grow_top) {
            self.resize(Divider::Top, 1);
        } else if matches(key, &config.keymap.shrink_top) {
            self.resize(Divider::Top, -1);
        } else if matches(key, &config.keymap.reset_sizes) {
            self.sizes = Sizes::default();
            self.events_height = DEFAULT_EVENTS_HEIGHT;
        } else if matches(key, &config.keymap.redraw) {
            self.redraw = true;
        } else if matches(key, &config.keymap.mouse) {
            self.mouse = !self.mouse;
        } else if matches(key, &config.keymap.clear_sort) {
            self.sort = None;
        } else if let Some(sort_key) = sort_key_for(key.code) {
            self.sort_by(sort_key);
        } else {
            self.on_navigation_key(key, config);
        }
    }

    /// Sort the VM list by a column, or turn it around when it is sorted by
    /// that column already.
    pub fn sort_by(&mut self, key: SortKey) {
        let direction = match self.sort {
            Some(Sort {
                key: current,
                direction: SortDirection::Ascending,
            }) if current == key => SortDirection::Descending,
            _ => SortDirection::Ascending,
        };
        self.sort = Some(Sort { key, direction });
    }

    /// The bottom bar is gone, so a command that will not run says why in the
    /// events panel.
    fn log_command_refused(&mut self, reason: &str) {
        let (host, domain) = self
            .selected_entry()
            .map(|entry| (entry.host.to_string(), entry.domain.name.clone()))
            .unwrap_or_default();
        let event = events::error_event(&host, &domain, reason, events::now_ms());
        self.apply_event(event);
    }

    /// Run the selected command of the commands popup, and close the popup.
    ///
    /// An action opens its confirmation first. A command that cannot run
    /// leaves the popup open.
    pub fn run_selected_command(&mut self) {
        let Some(command) = self.commands().into_iter().nth(self.selected_command) else {
            return;
        };
        if let Some(reason) = &command.disabled {
            self.log_command_refused(reason);
            return;
        }
        self.popup = None;
        match command.run {
            Run::Connect => self.request_targets(),
            Run::Inspect => self.request_inspect(),
            Run::Action(action) => {
                let Some(entry) = self.selected_entry() else {
                    return;
                };
                self.popup = Some(Popup::Confirm {
                    action,
                    host: entry.host.to_string(),
                    domain: entry.domain.name.clone(),
                });
            }
        }
    }

    /// Handle a key while the event search bar is open.
    fn on_search_key(&mut self, key: KeyEvent) {
        let Some(mut input) = self.event_search_input.take() else {
            return;
        };
        match key.code {
            // Escape cancels the search and drops what was typed.
            KeyCode::Esc => {}
            KeyCode::Enter => {
                self.event_search = input;
            }
            KeyCode::Backspace => {
                input.pop();
                self.event_search_input = Some(input);
            }
            KeyCode::Char(character) if key.modifiers.is_empty() => {
                input.push(character);
                self.event_search_input = Some(input);
            }
            _ => self.event_search_input = Some(input),
        }
    }

    /// Handle the keys that move around the list of the panel.
    fn on_navigation_key(&mut self, key: KeyEvent, config: &Config) {
        let down = key.code == KeyCode::Down || matches(key, &config.keymap.down);
        let up = key.code == KeyCode::Up || matches(key, &config.keymap.up);

        if down {
            self.select_next();
        } else if up {
            self.select_previous();
        }
        match key.code {
            KeyCode::Home => self.selected = 0,
            KeyCode::End => {
                let count = self.visible_domains().len();
                self.selected = count.saturating_sub(1);
            }
            _ => {}
        }
    }

    /// Handle a key while the filter bar is open.
    fn on_filter_key(&mut self, key: KeyEvent) {
        let Some(mut input) = self.filter_input.take() else {
            return;
        };
        match key.code {
            // Escape cancels the filter and drops what was typed.
            KeyCode::Esc => {}
            KeyCode::Enter => {
                self.filter = input;
                self.clamp_selection();
            }
            KeyCode::Backspace => {
                input.pop();
                self.filter_input = Some(input);
            }
            KeyCode::Char(character) if key.modifiers.is_empty() => {
                input.push(character);
                self.filter_input = Some(input);
            }
            _ => self.filter_input = Some(input),
        }
    }

    /// Move a divider by some cells from where it was drawn.
    fn resize(&mut self, divider: Divider, by: i32) {
        if let Some(size) = *self.drawn_sizes.at(divider) {
            *self.sizes.at(divider) = Some(moved(size, by));
        }
    }

    /// Take hold of a divider with the mouse.
    pub fn grab(&mut self, divider: Divider, row: u16, column: u16) {
        self.drag = self.drawn_sizes.at(divider).map(|size| Drag {
            divider,
            size,
            from: (row, column),
        });
    }

    /// Move the divider the mouse holds to where the mouse is.
    fn drag_to(&mut self, row: u16, column: u16) {
        let Some(drag) = self.drag else {
            return;
        };
        let by = match drag.divider {
            Divider::Columns | Divider::ChartColumns => i32::from(column) - i32::from(drag.from.1),
            Divider::Top | Divider::Events | Divider::ChartRows => {
                i32::from(row) - i32::from(drag.from.0)
            }
        };
        *self.sizes.at(drag.divider) = Some(moved(drag.size, by));
    }

    /// Handle one mouse event.
    ///
    /// The wheel scrolls the inspect popup, and never the list under a popup.
    pub fn on_mouse(&mut self, mouse: MouseEvent) {
        match mouse.kind {
            MouseEventKind::Drag(MouseButton::Left) => {
                self.drag_to(mouse.row, mouse.column);
                return;
            }
            MouseEventKind::Up(_) => {
                self.drag = None;
                return;
            }
            _ => {}
        }
        if let Some(popup) = &self.popup {
            let inspecting = matches!(popup, Popup::Inspect { .. });
            match mouse.kind {
                MouseEventKind::ScrollUp if inspecting => {
                    self.inspect_scroll = self.inspect_scroll.saturating_sub(1);
                }
                MouseEventKind::ScrollDown if inspecting => self.inspect_scroll += 1,
                _ => {}
            }
            return;
        }
        match mouse.kind {
            MouseEventKind::ScrollUp => self.select_previous(),
            MouseEventKind::ScrollDown => self.select_next(),
            _ => {}
        }
    }

    /// Keep the selected command inside the list.
    fn clamp_command(&mut self) {
        let count = self.commands().len();
        if count == 0 {
            self.selected_command = 0;
        } else if self.selected_command >= count {
            self.selected_command = count - 1;
        }
    }

    /// Keep the selection inside the list.
    fn clamp_selection(&mut self) {
        let count = self.visible_domains().len();
        if count == 0 {
            self.selected = 0;
        } else if self.selected >= count {
            self.selected = count - 1;
        }
    }
}

impl Default for App {
    fn default() -> Self {
        Self::new(false)
    }
}

/// A size after its divider moved by some cells. The panels keep it inside the
/// screen when they are drawn.
fn moved(size: u16, by: i32) -> u16 {
    (i32::from(size) + by).clamp(1, i32::from(u16::MAX)) as u16
}

/// Whether a domain in this state has a screen or a console to connect to.
fn can_connect(state: DomainState) -> bool {
    !matches!(
        state,
        DomainState::Shutoff | DomainState::Crashed | DomainState::Unknown
    )
}

/// Whether a key press matches a configured key.
///
/// A key with a control or an alt modifier is never the same as the plain
/// key, so Ctrl+q does not quit when q does.
fn matches(key: KeyEvent, spec: &str) -> bool {
    parse_key(spec) == Some(key.code)
        && !key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
}

/// The column a digit key sorts by.
fn sort_key_for(code: KeyCode) -> Option<SortKey> {
    match code {
        KeyCode::Char('1') => Some(SortKey::Name),
        KeyCode::Char('2') => Some(SortKey::State),
        KeyCode::Char('3') => Some(SortKey::Vcpus),
        KeyCode::Char('4') => Some(SortKey::Cpu),
        KeyCode::Char('5') => Some(SortKey::Memory),
        KeyCode::Char('6') => Some(SortKey::Disk),
        KeyCode::Char('7') => Some(SortKey::Net),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::{Action, STATS_PERIOD};
    use crate::connect::{Display, Protocol};
    use crate::meminfo::MemInfo;
    use crate::sample::{Balloon, Cgroup, Cpu, Disk, Memory, Net};
    use ratatui::crossterm::event::KeyModifiers;

    fn key(character: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(character), KeyModifiers::NONE)
    }

    fn domain(name: &str, vcpus: u32, cpu: Option<f64>) -> Domain {
        Domain {
            id: Some(1),
            uuid: format!("uuid-{name}"),
            name: name.to_string(),
            state: DomainState::Running,
            persistent: true,
            vcpus,
            memory: Memory {
                used_bytes: Some(512),
                max_bytes: 1024,
                ..Memory::default()
            },
            balloon: Balloon {
                present: true,
                stats_period_set: true,
            },
            kind: DomainKind::Vm,
            os: None,
            agent_connected: None,
            cpu: Cpu {
                time_ns: Some(1),
                percent: cpu,
            },
            disk: Disk {
                read_bytes: 0,
                write_bytes: 0,
                read_per_s: None,
                write_per_s: None,
            },
            net: Net {
                rx_bytes: 0,
                tx_bytes: 0,
                rx_per_s: None,
                tx_per_s: None,
            },
            disks: Vec::new(),
            interfaces: Vec::new(),
            cgroup: Cgroup::default(),
        }
    }

    fn app_with(domains: Vec<Domain>) -> App {
        let mut app = App::new(false);
        app.apply_sample(sample_with(domains));
        app
    }

    fn sample_with(domains: Vec<Domain>) -> Sample {
        Sample {
            at_ms: 0,
            interval_ms: 1000,
            host: crate::sample::HostInfo {
                uri: "test:///default".to_string(),
                cpus: 16,
                memory_bytes: 1024,
                ..crate::sample::HostInfo::default()
            },
            domains,
            errors: Vec::new(),
        }
    }

    #[test]
    fn a_digit_sorts_by_that_column() {
        // "a" has fewer vCPUs but more CPU time, so the two sorts differ.
        let mut app = app_with(vec![domain("b", 4, Some(1.0)), domain("a", 1, Some(9.0))]);
        let config = Config::default();

        app.on_key(key('3'), &config);
        assert_eq!(app.sort.map(|sort| sort.key), Some(SortKey::Vcpus));
        assert_eq!(app.visible_domains()[0].domain.name, "a");

        app.on_key(key('4'), &config);
        assert_eq!(app.visible_domains()[0].domain.name, "b");
    }

    #[test]
    fn the_same_digit_reverses_the_sort() {
        let mut app = app_with(vec![domain("b", 1, None), domain("a", 4, None)]);
        let config = Config::default();

        app.on_key(key('3'), &config);
        assert_eq!(app.visible_domains()[0].domain.name, "b");

        app.on_key(key('3'), &config);
        assert_eq!(app.visible_domains()[0].domain.name, "a");
        assert_eq!(
            app.sort.map(|sort| sort.direction),
            Some(SortDirection::Descending)
        );
    }

    #[test]
    fn a_missing_value_is_last_in_both_directions() {
        let mut app = app_with(vec![
            domain("off", 1, None),
            domain("idle", 1, Some(1.0)),
            domain("busy", 1, Some(9.0)),
        ]);
        let config = Config::default();
        let names = |app: &App| -> Vec<String> {
            app.visible_domains()
                .iter()
                .map(|entry| entry.domain.name.clone())
                .collect()
        };

        app.on_key(key('4'), &config);
        assert_eq!(names(&app), ["idle", "busy", "off"]);

        app.on_key(key('4'), &config);
        assert_eq!(names(&app), ["busy", "idle", "off"]);
    }

    #[test]
    fn zero_clears_the_sort() {
        let mut app = app_with(vec![domain("a", 1, None)]);
        let config = Config::default();

        app.on_key(key('3'), &config);
        app.on_key(key('0'), &config);

        assert_eq!(app.sort, None);
    }

    #[test]
    fn the_filter_narrows_the_list() {
        let mut app = app_with(vec![domain("web", 1, None), domain("db", 1, None)]);
        let config = Config::default();

        app.on_key(key('/'), &config);
        for character in "we".chars() {
            app.on_key(key(character), &config);
        }
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &config);

        assert_eq!(app.filter, "we");
        assert_eq!(app.visible_domains().len(), 1);
        assert_eq!(app.visible_domains()[0].domain.name, "web");
    }

    #[test]
    fn escape_cancels_the_filter() {
        let mut app = app_with(vec![domain("web", 1, None)]);
        let config = Config::default();

        app.on_key(key('/'), &config);
        app.on_key(key('w'), &config);
        app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), &config);

        assert!(app.filter.is_empty());
        assert_eq!(app.visible_domains().len(), 1);
    }

    #[test]
    fn tab_cycles_the_panels() {
        let mut app = App::new(false);
        let config = Config::default();

        app.on_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE), &config);
        assert_eq!(app.panel, Panel::Events);
        app.on_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE), &config);
        assert_eq!(app.panel, Panel::Vms);
        app.on_key(KeyEvent::new(KeyCode::BackTab, KeyModifiers::NONE), &config);
        assert_eq!(app.panel, Panel::Events);
    }

    #[test]
    fn the_events_panel_grows_shrinks_and_hides() {
        let mut app = App::new(false);
        let config = Config::default();

        assert!(app.events_visible, "the events panel starts open");

        app.on_key(key('='), &config);
        assert_eq!(app.events_height, 8);

        app.on_key(key('-'), &config);
        assert_eq!(app.events_height, 7);

        app.on_key(key('\\'), &config);
        assert!(!app.events_visible);

        app.on_key(key('\\'), &config);
        assert!(app.events_visible);
    }

    #[test]
    fn the_events_panel_has_a_line_for_every_event_it_shows() {
        let mut app = App::new(false);
        assert_eq!(app.events_lines(), 0, "no events, no panel");

        app.apply_event(crate::events::error_event(
            "qemu:///system",
            "web-01",
            "failed",
            0,
        ));
        app.apply_event(crate::events::error_event(
            "qemu:///system",
            "db-02",
            "failed",
            0,
        ));
        assert_eq!(app.events_lines(), 2);

        // A search shows the events it matches, and a line that says none do.
        app.event_search = "db-02".to_string();
        assert_eq!(app.events_lines(), 1);
        app.event_search = "nothing matches".to_string();
        assert_eq!(app.events_lines(), 1);

        app.events_visible = false;
        assert_eq!(app.events_lines(), 0, "the key still hides it");
    }

    #[test]
    fn the_events_panel_is_shown_once_there_is_an_event() {
        let mut app = App::new(false);
        assert!(!app.events_shown(), "no events, no panel");

        app.apply_event(crate::events::error_event(
            "qemu:///system",
            "web-01",
            "failed",
            0,
        ));
        assert!(app.events_shown());

        // A search that matches nothing keeps the panel, which shows the
        // search.
        app.event_search = "nothing matches".to_string();
        assert!(app.events_shown());

        app.events_visible = false;
        assert!(!app.events_shown(), "the key still hides it");
    }

    #[test]
    fn the_selection_moves_and_stays_inside_the_list() {
        let mut app = app_with(vec![domain("a", 1, None), domain("b", 1, None)]);
        let config = Config::default();

        app.on_key(key('j'), &config);
        assert_eq!(app.selected, 1);

        app.on_key(key('j'), &config);
        assert_eq!(app.selected, 1);

        app.on_key(key('k'), &config);
        assert_eq!(app.selected, 0);

        app.on_key(KeyEvent::new(KeyCode::End, KeyModifiers::NONE), &config);
        assert_eq!(app.selected, 1);

        app.on_key(KeyEvent::new(KeyCode::Home, KeyModifiers::NONE), &config);
        assert_eq!(app.selected, 0);
    }

    #[test]
    fn the_help_popup_opens_and_closes() {
        let mut app = App::new(false);
        let config = Config::default();

        app.on_key(key('h'), &config);
        assert_eq!(app.popup, Some(Popup::Help));

        app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), &config);
        assert_eq!(app.popup, None);
    }

    #[test]
    fn the_quit_key_stops_libvirt_top() {
        let mut app = App::new(false);
        let config = Config::default();

        app.on_key(key('q'), &config);

        assert!(app.quit);
    }

    #[test]
    fn the_mouse_key_toggles_mouse_capture() {
        let mut app = App::new(false);
        let config = Config::default();

        app.on_key(key('m'), &config);

        assert!(!app.mouse);
    }

    #[test]
    fn the_wheel_moves_the_selection() {
        let mut app = app_with(vec![domain("a", 1, None), domain("b", 1, None)]);

        app.on_mouse(MouseEvent {
            kind: MouseEventKind::ScrollDown,
            column: 0,
            row: 0,
            modifiers: KeyModifiers::NONE,
        });
        assert_eq!(app.selected, 1);

        app.on_mouse(MouseEvent {
            kind: MouseEventKind::ScrollUp,
            column: 0,
            row: 0,
            modifiers: KeyModifiers::NONE,
        });
        assert_eq!(app.selected, 0);
    }

    #[test]
    fn a_failing_meminfo_read_is_logged_once_until_it_changes() {
        let mut app = App::new(true);

        app.log_meminfo_error("test:///default", "web-01", "the agent refused");
        app.log_meminfo_error("test:///default", "web-01", "the agent refused");
        assert_eq!(app.events.len(), 1, "the same failure is not repeated");
        assert!(app.events[0].is_error());
        assert_eq!(app.events[0].detail.as_deref(), Some("the agent refused"));

        // A different reason is news again.
        app.log_meminfo_error("test:///default", "web-01", "the agent is gone");
        assert_eq!(app.events.len(), 2);

        // So is the same reason on another domain.
        app.log_meminfo_error("test:///default", "db-02", "the agent is gone");
        assert_eq!(app.events.len(), 3);
    }

    #[test]
    fn a_meminfo_error_is_logged_again_after_a_while() {
        let mut app = App::new(true);
        let first = Instant::now();
        let key = ("test:///default".to_string(), "web-01".to_string());
        app.remember_meminfo_error(key.clone(), "the agent refused", first);

        // A while later, the same failure is news again.
        let later = first + std::time::Duration::from_secs(600);
        assert!(!app.meminfo_error_is_old_news(&key, "the agent refused", later));

        // Another reason is news right away.
        let soon = first + std::time::Duration::from_secs(1);
        assert!(!app.meminfo_error_is_old_news(&key, "the agent is gone", soon));
        assert!(app.meminfo_error_is_old_news(&key, "the agent refused", soon));
    }

    #[test]
    fn a_meminfo_that_reads_clears_the_failure() {
        let mut app = App::new(true);
        app.log_meminfo_error("test:///default", "web-01", "the agent refused");

        app.show_meminfo(
            "test:///default",
            "uuid-web".to_string(),
            "web-01".to_string(),
            MemInfo::default(),
        );

        assert!(
            !app.meminfo_errors
                .contains_key(&("test:///default".to_string(), "web-01".to_string())),
            "a read that works forgets the last failure"
        );
    }

    #[test]
    fn the_event_search_filters_the_events() {
        let mut app = App::new(false);
        app.apply_event(Event {
            host: "test:///default".to_string(),
            domain: "web-01".to_string(),
            kind: "started".to_string(),
            detail: Some("booted".to_string()),
            at_ms: 0,
        });
        app.apply_event(Event {
            host: "test:///default".to_string(),
            domain: "db-02".to_string(),
            kind: "stopped".to_string(),
            detail: Some("shutdown".to_string()),
            at_ms: 0,
        });
        let config = Config::default();

        assert_eq!(app.visible_events().len(), 2);

        // The newest event comes first.
        assert_eq!(app.visible_events()[0].domain, "db-02");

        app.on_key(key('#'), &config);
        for character in "web".chars() {
            app.on_key(key(character), &config);
        }
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &config);

        assert_eq!(app.event_search, "web");
        assert_eq!(app.visible_events().len(), 1);
        assert_eq!(app.visible_events()[0].domain, "web-01");
    }

    #[test]
    fn the_domains_of_every_host_are_in_the_list() {
        let mut app = App::new(false);
        app.apply_sample(sample_with(vec![domain("web", 1, None)]));
        let mut other = sample_with(vec![domain("db", 1, None)]);
        other.host.uri = "qemu+ssh://server/system".to_string();
        app.apply_sample(other);

        let entries = app.visible_domains();

        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].host, "test:///default");
        assert_eq!(entries[0].domain.name, "web");
        assert_eq!(entries[1].host, "qemu+ssh://server/system");
        assert_eq!(entries[1].domain.name, "db");
    }

    #[test]
    fn a_sample_preserves_selection_on_the_host_of_a_shared_uuid() {
        let mut app = App::new(false);
        let first = sample_with(vec![domain("test", 1, None)]);
        let mut second = first.clone();
        second.host.uri = "test://***@/default [2]".to_string();
        app.apply_sample(first.clone());
        app.apply_sample(second);
        app.selected = 1;

        app.apply_sample(first);

        assert_eq!(
            app.selected_entry().unwrap().host,
            "test://***@/default [2]"
        );
    }

    #[test]
    fn a_guest_request_on_one_connection_does_not_throttle_the_same_uuid_on_another() {
        let mut app = App::new(true);
        app.guest_meminfo_enabled = true;
        let first = sample_with(vec![domain("test", 1, None)]);
        let mut second = first.clone();
        second.host.uri = "test://second/default".to_string();
        app.apply_sample(first);
        assert!(matches!(
            app.take_pending_request(),
            Some(Request::Interfaces { host, .. }) if host == "test:///default"
        ));
        app.request_meminfo_for_screen(1);
        assert!(matches!(
            app.take_pending_request(),
            Some(Request::MemInfo { host, .. }) if host == "test:///default"
        ));

        app.apply_sample(second);
        app.select_row(1);
        assert!(matches!(
            app.take_pending_request(),
            Some(Request::Interfaces { host, .. }) if host == "test://second/default"
        ));
        app.request_meminfo_for_screen(2);
        assert!(matches!(
            app.take_pending_request(),
            Some(Request::MemInfo { host, .. }) if host == "test://second/default"
        ));
        assert_eq!(app.take_pending_request(), None);
    }

    #[test]
    fn the_inspect_key_asks_for_the_xml() {
        let mut app = app_with(vec![domain("web", 1, None)]);
        let config = Config::default();
        // The addresses of the selection are asked for first.
        assert!(matches!(
            app.take_pending_request(),
            Some(Request::Interfaces { .. })
        ));

        app.on_key(key('i'), &config);

        assert_eq!(
            app.take_pending_request(),
            Some(Request::Xml {
                host: "test:///default".to_string(),
                domain: "web".to_string(),
            })
        );
    }

    #[test]
    fn the_inspect_key_asks_for_meminfo_when_enabled() {
        let mut app = App::new(true);
        app.guest_meminfo_enabled = true;
        app.apply_sample(sample_with(vec![domain("web", 1, None)]));
        let config = Config::default();

        // The sample asked for the addresses of the selected VM already.
        assert!(matches!(
            app.take_pending_request(),
            Some(Request::Interfaces { .. })
        ));

        app.on_key(key('i'), &config);

        assert_eq!(
            app.take_pending_request(),
            Some(Request::Xml {
                host: "test:///default".to_string(),
                domain: "web".to_string(),
            })
        );
        assert_eq!(
            app.take_pending_request(),
            Some(Request::Guest {
                host: "test:///default".to_string(),
                domain: "web".to_string(),
            })
        );
        assert_eq!(
            app.take_pending_request(),
            Some(Request::MemInfo {
                host: "test:///default".to_string(),
                domain: "web".to_string(),
                uuid: "uuid-web".to_string(),
                xml_name: "web".to_string(),
            })
        );
    }

    #[test]
    fn the_inspect_popup_shows_the_xml() {
        let mut app = app_with(vec![domain("web", 1, None)]);

        app.show_inspect(
            "test:///default".to_string(),
            "web".to_string(),
            "<domain/>".to_string(),
        );

        assert!(matches!(app.popup, Some(Popup::Inspect { .. })));
    }

    fn meminfo(total: u64, swap_total: u64, swap_free: u64) -> MemInfo {
        MemInfo {
            total_bytes: Some(total),
            swap_total_bytes: Some(swap_total),
            swap_free_bytes: Some(swap_free),
            ..MemInfo::default()
        }
    }

    #[test]
    fn the_memory_of_another_vm_is_not_shown_in_the_popup() {
        let mut app = app_with(vec![domain("web", 1, None), domain("db", 1, None)]);
        app.show_inspect(
            "test:///default".to_string(),
            "web".to_string(),
            "<domain/>".to_string(),
        );

        app.show_meminfo(
            "test:///default",
            "uuid-db".to_string(),
            "db".to_string(),
            meminfo(1024, 2048, 1024),
        );

        assert_eq!(app.meminfo("test:///default", "uuid-web"), None);
    }

    #[test]
    fn the_memory_of_the_old_vm_leaves_the_popup() {
        let mut app = app_with(vec![domain("web", 1, None), domain("db", 1, None)]);
        app.show_inspect(
            "test:///default".to_string(),
            "web".to_string(),
            "<domain/>".to_string(),
        );
        app.show_meminfo(
            "test:///default",
            "uuid-web".to_string(),
            "web".to_string(),
            meminfo(1024, 2048, 1024),
        );

        app.show_inspect(
            "test:///default".to_string(),
            "db".to_string(),
            "<domain/>".to_string(),
        );

        assert_eq!(app.meminfo, None);
        assert_eq!(app.guest, None);
    }

    #[test]
    fn the_memory_of_a_vm_outlives_the_popup() {
        let mut app = app_with(vec![domain("web", 1, None), domain("db", 1, None)]);
        app.show_inspect(
            "test:///default".to_string(),
            "web".to_string(),
            "<domain/>".to_string(),
        );
        app.show_meminfo(
            "test:///default",
            "uuid-web".to_string(),
            "web".to_string(),
            meminfo(1024, 2048, 1024),
        );

        // Closing the popup or inspecting another VM only takes the numbers
        // away from the popup; they are kept for the devices panel.
        app.show_inspect(
            "test:///default".to_string(),
            "db".to_string(),
            "<domain/>".to_string(),
        );

        assert_eq!(
            app.meminfo("test:///default", "uuid-web"),
            Some(meminfo(1024, 2048, 1024)).as_ref()
        );
        assert_eq!(app.meminfo("test:///default", "uuid-db"), None);
    }

    #[test]
    fn the_vms_on_the_screen_are_asked_for_their_meminfo() {
        let mut app = App::new(true);
        app.guest_meminfo_enabled = true;
        app.apply_sample(sample_with(vec![
            domain("web", 1, None),
            domain("db", 1, None),
        ]));
        app.visible_rows = 1;
        assert!(matches!(
            app.take_pending_request(),
            Some(Request::Interfaces { .. })
        ));

        // Only the row the user can see is read.
        app.request_meminfo_for_screen(1);

        assert_eq!(
            app.take_pending_request(),
            Some(Request::MemInfo {
                host: "test:///default".to_string(),
                domain: "web".to_string(),
                uuid: "uuid-web".to_string(),
                xml_name: "web".to_string(),
            })
        );
        assert_eq!(app.take_pending_request(), None);
    }

    #[test]
    fn a_scrolled_list_reads_the_meminfo_of_the_rows_it_shows() {
        let mut app = App::new(true);
        app.guest_meminfo_enabled = true;
        app.visible_rows = 1;
        app.apply_sample(sample_with(vec![
            domain("web", 1, None),
            domain("db", 1, None),
        ]));
        app.select_row(1);
        // The addresses of both selections are asked for first.
        for _ in 0..2 {
            assert!(matches!(
                app.take_pending_request(),
                Some(Request::Interfaces { .. })
            ));
        }

        app.request_meminfo_for_screen(app.visible_rows);

        assert!(matches!(
            app.take_pending_request(),
            Some(Request::MemInfo { domain, .. }) if domain == "db"
        ));
        assert_eq!(app.take_pending_request(), None);
    }

    #[test]
    fn a_fresh_meminfo_is_not_asked_for_again() {
        let mut app = App::new(true);
        app.guest_meminfo_enabled = true;
        app.apply_sample(sample_with(vec![domain("web", 1, None)]));
        // The addresses of the selection are asked for first.
        assert!(matches!(
            app.take_pending_request(),
            Some(Request::Interfaces { .. })
        ));
        app.request_meminfo_for_screen(5);
        assert!(app.take_pending_request().is_some());

        app.request_meminfo_for_screen(5);

        assert_eq!(app.take_pending_request(), None);
    }

    #[test]
    fn without_the_option_the_screen_is_not_asked() {
        let mut app = App::new(true);
        app.read_write = false;
        app.apply_sample(sample_with(vec![domain("web", 1, None)]));
        // The addresses of the selection are asked for all the same.
        assert!(matches!(
            app.take_pending_request(),
            Some(Request::Interfaces { .. })
        ));

        app.request_meminfo_for_screen(5);

        assert_eq!(app.take_pending_request(), None);
    }

    #[test]
    fn a_shut_off_vm_has_no_agent_to_ask() {
        let mut app = App::new(true);
        app.guest_meminfo_enabled = true;
        let mut off = domain("web", 1, None);
        off.state = DomainState::Shutoff;
        app.apply_sample(sample_with(vec![off]));
        app.read_write = false;

        app.request_meminfo_for_screen(5);

        assert_eq!(app.take_pending_request(), None);
    }

    #[test]
    fn the_commands_fit_the_state_of_the_domain() {
        let mut app = App::new(true);
        app.apply_sample(sample_with(vec![domain("web", 1, None)]));

        let labels: Vec<String> = app
            .commands()
            .iter()
            .map(|command| command.label.clone())
            .collect();
        assert!(labels.contains(&"shutdown".to_string()));
        assert!(labels.contains(&"reboot".to_string()));
        assert!(labels.contains(&"suspend".to_string()));
        assert!(!labels.contains(&"start".to_string()));

        let mut shutoff = domain("db", 1, None);
        shutoff.state = DomainState::Shutoff;
        app.apply_sample(sample_with(vec![shutoff]));

        let labels: Vec<String> = app
            .commands()
            .iter()
            .map(|command| command.label.clone())
            .collect();
        assert!(labels.contains(&"start".to_string()));
        assert!(!labels.contains(&"shutdown".to_string()));
    }

    #[test]
    fn a_domain_without_a_balloon_has_no_stats_period_command() {
        let mut without_balloon = domain("web", 1, None);
        without_balloon.balloon = Balloon {
            present: false,
            stats_period_set: false,
        };
        let app = app_with(vec![without_balloon]);

        let labels: Vec<String> = app
            .commands()
            .iter()
            .map(|command| command.label.clone())
            .collect();
        assert!(
            !labels
                .iter()
                .any(|label| label.starts_with("set stats period")),
            "{labels:?}"
        );
    }

    #[test]
    fn a_balloon_domain_offers_the_stats_period() {
        let app = app_with(vec![domain("web", 1, None)]);
        let command = app
            .commands()
            .into_iter()
            .find(|command| command.label.starts_with("set stats period"))
            .expect("the stats period command");

        assert_eq!(command.label, "set stats period 10s");
        assert_eq!(command.disabled, Some("needs --rw".to_string()));

        let mut writable = App::new(true);
        writable.apply_sample(sample_with(vec![domain("web", 1, None)]));
        let command = writable
            .commands()
            .into_iter()
            .find(|command| command.label.starts_with("set stats period"))
            .expect("the stats period command");
        assert_eq!(command.disabled, None);
    }

    #[test]
    fn enter_asks_before_an_action_runs() {
        let mut app = App::new(true);
        app.apply_sample(sample_with(vec![domain("web", 1, None)]));
        let config = Config::default();
        app.open_commands();
        app.selected_command = app
            .commands()
            .iter()
            .position(|command| command.label.starts_with("set stats period"))
            .expect("the stats period command");

        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &config);
        assert!(
            matches!(app.popup, Some(Popup::Confirm { .. })),
            "the confirmation popup should be open"
        );

        app.on_key(key('y'), &config);
        assert!(app.popup.is_none());

        let (action, host, domain) = app.take_pending_action().expect("an action to run");
        assert_eq!(action, Action::SetStatsPeriod(STATS_PERIOD));
        assert_eq!(host, "test:///default");
        assert_eq!(domain, "web");
    }

    #[test]
    fn escape_cancels_an_action() {
        let mut app = App::new(true);
        app.apply_sample(sample_with(vec![domain("web", 1, None)]));
        let config = Config::default();

        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &config);
        app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), &config);

        assert!(app.popup.is_none());
        assert!(app.take_pending_action().is_none());
    }

    #[test]
    fn a_read_only_connection_cannot_run_a_command() {
        let mut app = App::new(false);
        app.apply_sample(sample_with(vec![domain("web", 1, None)]));
        let config = Config::default();
        app.open_commands();

        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &config);

        assert!(
            matches!(app.popup, Some(Popup::Commands { .. })),
            "no action without --rw"
        );
        let event = app.events.first().expect("the refusal is logged");
        assert!(event.is_error());
        assert_eq!(event.domain, "web");
        assert_eq!(event.detail.as_deref(), Some("needs --rw"));
    }

    #[test]
    fn enter_opens_the_commands_of_the_selected_domain() {
        let mut app = App::new(true);
        app.apply_sample(sample_with(vec![
            domain("web", 1, None),
            domain("db", 1, None),
        ]));
        let config = Config::default();
        app.on_key(key('j'), &config);

        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &config);

        assert!(
            matches!(&app.popup, Some(Popup::Commands { uuid, .. }) if uuid == "uuid-db"),
            "{:?}",
            app.popup
        );
        assert!(app.take_pending_action().is_none());

        app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), &config);
        assert_eq!(app.popup, None);
    }

    #[test]
    fn without_a_domain_there_are_no_commands_to_open() {
        let mut app = App::new(true);
        app.open_commands();
        assert_eq!(app.popup, None);
    }

    #[test]
    fn the_commands_close_when_their_domain_goes_away() {
        let mut app = App::new(true);
        app.apply_sample(sample_with(vec![
            domain("web", 1, None),
            domain("db", 1, None),
        ]));
        app.open_commands();

        app.apply_sample(sample_with(vec![
            domain("web", 1, None),
            domain("db", 1, None),
        ]));
        assert!(app.popup.is_some(), "a sample keeps the popup");

        app.apply_sample(sample_with(vec![domain("db", 1, None)]));
        assert_eq!(app.popup, None, "the selection is another domain now");
    }

    #[test]
    fn inspect_is_a_command_that_also_runs_read_only() {
        let mut app = App::new(false);
        app.apply_sample(sample_with(vec![domain("web", 1, None)]));
        app.pending_requests.clear();
        app.open_commands();
        app.select_command(1);

        app.on_key(
            KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
            &Config::default(),
        );

        assert_eq!(app.popup, None);
        assert!(matches!(
            app.take_pending_request(),
            Some(Request::Xml { domain, .. }) if domain == "web"
        ));
    }

    #[test]
    fn the_command_selection_moves_with_the_keys() {
        let mut app = App::new(true);
        app.apply_sample(sample_with(vec![domain("web", 1, None)]));
        let config = Config::default();
        app.open_commands();

        let count = app.commands().len();
        assert!(count > 1, "the panel needs more than one command");

        app.on_key(key('j'), &config);
        assert_eq!(app.selected_command, 1);

        app.on_key(key('j'), &config);
        assert_eq!(app.selected_command, 2);

        app.on_key(key('k'), &config);
        assert_eq!(app.selected_command, 1);
    }

    #[test]
    fn the_confirmation_needs_the_confirm_key() {
        let mut app = App::new(true);
        app.apply_sample(sample_with(vec![domain("web", 1, None)]));
        let config = Config::default();
        app.open_commands();
        // The first two commands need no confirmation.
        app.select_command(2);

        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &config);
        assert!(matches!(app.popup, Some(Popup::Confirm { .. })));

        // Enter does not run the command a second time.
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &config);
        assert!(
            matches!(app.popup, Some(Popup::Confirm { .. })),
            "the popup should still be open"
        );
        assert!(app.take_pending_action().is_none());

        app.on_key(key('y'), &config);
        assert!(app.take_pending_action().is_some());
    }

    #[test]
    fn the_only_lifecycle_command_of_a_paused_domain_is_resume() {
        let mut paused = domain("web", 1, None);
        paused.state = DomainState::Paused;
        let app = app_with(vec![paused]);

        let labels: Vec<String> = app
            .commands()
            .iter()
            .map(|command| command.label.clone())
            .collect();

        assert_eq!(
            labels,
            vec![
                "connect".to_string(),
                "inspect".to_string(),
                "resume".to_string(),
                "set stats period 10s".to_string()
            ]
        );
    }

    #[test]
    fn a_control_key_is_not_the_plain_key() {
        let mut app = App::new(true);
        let config = Config::default();
        let quit = KeyEvent::new(KeyCode::Char('q'), KeyModifiers::CONTROL);

        app.on_key(quit, &config);

        assert!(!app.quit, "ctrl+q should not quit");
    }

    #[test]
    fn ctrl_c_quits() {
        let mut app = App::new(true);
        let config = Config::default();
        let interrupt = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);

        app.on_key(interrupt, &config);

        assert!(app.quit);
    }

    #[test]
    fn the_memory_hint_explains_what_is_missing() {
        let mut app = app_with(vec![domain("web", 1, None)]);
        assert_eq!(app.memory_hint(), None, "a domain with a full balloon");

        let mut without_balloon = domain("db", 1, None);
        without_balloon.balloon = Balloon {
            present: false,
            stats_period_set: false,
        };
        app.apply_sample(sample_with(vec![without_balloon]));
        let hint = app.memory_hint().expect("a hint about the balloon");
        assert!(hint.contains("no balloon driver"), "{hint}");

        let mut without_period = domain("cache", 1, None);
        without_period.balloon = Balloon {
            present: true,
            stats_period_set: false,
        };
        app.apply_sample(sample_with(vec![without_period]));
        let hint = app.memory_hint().expect("a hint about the stats period");
        assert!(hint.contains("stats period"), "{hint}");
    }

    #[test]
    fn a_new_sample_keeps_the_selected_domain() {
        let mut app = app_with(vec![domain("a", 1, None), domain("b", 1, None)]);
        app.select_row(1);
        assert_eq!(app.selected_name().as_deref(), Some("b"));

        app.apply_sample(Sample {
            at_ms: 1000,
            interval_ms: 1000,
            host: crate::sample::HostInfo {
                uri: "test:///default".to_string(),
                cpus: 16,
                memory_bytes: 1024,
                ..crate::sample::HostInfo::default()
            },
            domains: vec![
                domain("a", 1, None),
                domain("b", 1, None),
                domain("c", 1, None),
            ],
            errors: Vec::new(),
        });

        assert_eq!(app.selected_name().as_deref(), Some("b"));
    }

    #[test]
    fn the_addresses_are_asked_for_again_while_the_selection_stays() {
        let mut app = App::new(true);
        app.apply_sample(sample_with(vec![domain("web", 1, None)]));
        // The first frame takes the request of the selection.
        while app.take_pending_request().is_some() {}

        // The addresses go stale and the VM stays selected: the next sample
        // asks again, since a read that never happened would leave the IP
        // off the row for good.
        app.meminfo_interval = Duration::ZERO;
        app.apply_sample(sample_with(vec![domain("web", 1, None)]));
        let asked = std::iter::from_fn(|| app.take_pending_request())
            .any(|request| matches!(request, Request::Interfaces { .. }));
        assert!(asked, "the addresses are asked for again");
    }

    #[test]
    fn a_failed_read_of_the_addresses_is_logged_once() {
        let mut app = App::new(true);
        app.apply_sample(sample_with(vec![domain("web", 1, None)]));

        app.address_failure(
            "test:///default",
            "web".to_string(),
            "the agent is not running".to_string(),
        );
        let logged: Vec<&Event> = app
            .events
            .iter()
            .filter(|event| {
                event
                    .detail
                    .as_deref()
                    .is_some_and(|d| d.contains("address"))
            })
            .collect();
        assert_eq!(logged.len(), 1, "the failure is logged: {:?}", app.events);
        let event = logged[0];
        assert_eq!(event.domain, "web");
        assert_eq!(event.kind, "error");
        assert!(
            event
                .detail
                .as_deref()
                .is_some_and(|detail| detail.contains("the agent is not running")),
            "the agent's own words are kept: {:?}",
            event.detail
        );

        // The same failure on the next tick is not logged again.
        app.address_failure(
            "test:///default",
            "web".to_string(),
            "the agent is not running".to_string(),
        );
        assert_eq!(
            app.events
                .iter()
                .filter(|event| event
                    .detail
                    .as_deref()
                    .is_some_and(|d| d.contains("address")))
                .count(),
            1
        );

        // A read that works, then fails another way, is logged anew.
        app.show_addresses("test:///default", "web", "uuid-web".to_string(), Vec::new());
        app.address_failure(
            "test:///default",
            "web".to_string(),
            "the command is disabled".to_string(),
        );
        assert_eq!(
            app.events
                .iter()
                .filter(|event| {
                    event
                        .detail
                        .as_deref()
                        .is_some_and(|d| d.contains("the command is disabled"))
                })
                .count(),
            1
        );
    }

    #[test]
    fn the_addresses_follow_the_selected_vm() {
        let mut app = App::new(true);
        app.apply_sample(sample_with(vec![
            domain("web", 1, None),
            domain("db", 1, None),
        ]));
        assert_eq!(
            app.take_pending_request(),
            Some(Request::Interfaces {
                host: "test:///default".to_string(),
                domain: "web".to_string(),
                uuid: "uuid-web".to_string(),
            })
        );
        app.show_addresses("test:///default", "web", "uuid-web".to_string(), Vec::new());

        // The same VM, seen again before its addresses are old.
        app.apply_sample(sample_with(vec![
            domain("web", 1, None),
            domain("db", 1, None),
        ]));
        assert_eq!(app.take_pending_request(), None);

        app.select_row(1);
        assert_eq!(
            app.take_pending_request(),
            Some(Request::Interfaces {
                host: "test:///default".to_string(),
                domain: "db".to_string(),
                uuid: "uuid-db".to_string(),
            })
        );
    }

    #[test]
    fn a_read_only_connection_asks_for_addresses_too() {
        // The host reads them from its DHCP leases, which a read-only
        // connection may.
        let mut app = App::new(false);
        app.apply_sample(sample_with(vec![domain("web", 1, None)]));

        assert_eq!(
            app.take_pending_request(),
            Some(Request::Interfaces {
                host: "test:///default".to_string(),
                domain: "web".to_string(),
                uuid: "uuid-web".to_string(),
            })
        );
    }

    fn container(name: &str) -> Domain {
        let mut container = domain(name, 1, None);
        container.kind = DomainKind::Container;
        container.balloon = Balloon {
            present: false,
            stats_period_set: false,
        };
        container
    }

    #[test]
    fn a_container_has_the_lifecycle_commands_and_no_balloon_hint() {
        let app = app_with(vec![container("ct-01")]);

        let labels: Vec<String> = app
            .commands()
            .into_iter()
            .map(|command| command.label)
            .collect();

        assert_eq!(
            labels,
            ["connect", "inspect", "shutdown", "reboot", "suspend"]
        );
        assert_eq!(app.memory_hint(), None);
    }

    #[test]
    fn a_container_has_no_guest_agent_to_ask() {
        let mut app = App::new(true);
        app.guest_meminfo_enabled = true;
        app.apply_sample(sample_with(vec![container("ct-01")]));
        while app.take_pending_request().is_some() {}

        app.request_meminfo_for_screen(10);
        app.on_key(key('i'), &Config::default());

        let mut requests = Vec::new();
        while let Some(request) = app.take_pending_request() {
            requests.push(request);
        }
        assert!(
            matches!(requests.as_slice(), [Request::Xml { .. }]),
            "only the XML is asked for: {requests:?}"
        );
    }

    /// A display of a VM, for the tests of the connect command.
    fn display(protocol: Protocol, port: u16) -> Target {
        Target::Display(Display {
            protocol,
            address: "127.0.0.1".to_string(),
            port,
        })
    }

    #[test]
    fn the_connect_key_asks_what_the_domain_offers() {
        let mut app = App::new(true);
        app.apply_sample(sample_with(vec![domain("web", 1, None)]));
        app.pending_requests.clear();

        app.on_key(key('c'), &Config::default());

        assert_eq!(
            app.take_pending_request(),
            Some(Request::Targets {
                host: "test:///default".to_string(),
                domain: "web".to_string(),
            })
        );
    }

    #[test]
    fn the_connect_command_runs_without_a_confirmation() {
        let mut app = App::new(true);
        app.apply_sample(sample_with(vec![domain("web", 1, None)]));
        app.pending_requests.clear();
        app.open_commands();
        assert_eq!(app.commands()[0].label, "connect");

        app.on_key(
            KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
            &Config::default(),
        );

        assert_eq!(app.popup, None);
        assert!(matches!(
            app.take_pending_request(),
            Some(Request::Targets { .. })
        ));
    }

    #[test]
    fn a_read_only_connection_does_not_connect_to_a_domain() {
        let mut app = App::new(false);
        app.apply_sample(sample_with(vec![domain("web", 1, None)]));
        app.pending_requests.clear();

        app.on_key(key('c'), &Config::default());

        assert_eq!(app.take_pending_request(), None);
        assert_eq!(app.events[0].detail.as_deref(), Some("needs --rw"));
    }

    #[test]
    fn a_stopped_domain_has_nothing_to_connect_to() {
        let mut app = App::new(true);
        let mut off = domain("web", 1, None);
        off.state = DomainState::Shutoff;
        app.apply_sample(sample_with(vec![off]));
        app.pending_requests.clear();

        assert!(app.commands().iter().all(|one| one.label != "connect"));
        app.on_key(key('c'), &Config::default());

        assert_eq!(app.take_pending_request(), None);
        assert_eq!(app.events[0].detail.as_deref(), Some("it is not running"));
    }

    #[test]
    fn the_user_picks_between_vnc_and_spice() {
        let mut app = App::new(true);
        let config = Config::default();
        app.show_targets(
            "test:///default".to_string(),
            "web".to_string(),
            vec![
                display(Protocol::Vnc, 5900),
                display(Protocol::Spice, 5901),
                Target::Console,
            ],
        );
        assert_eq!(app.take_pending_connection(), None);

        // The selection stops at both ends of the list.
        app.on_key(key('k'), &config);
        app.on_key(key('j'), &config);
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &config);

        assert_eq!(app.popup, None);
        assert_eq!(
            app.take_pending_connection(),
            Some(Connection {
                host: "test:///default".to_string(),
                domain: "web".to_string(),
                target: display(Protocol::Spice, 5901),
            })
        );
        assert_eq!(app.take_pending_connection(), None);
    }

    #[test]
    fn escape_leaves_the_connect_popup() {
        let mut app = App::new(true);
        app.show_targets(
            "test:///default".to_string(),
            "web".to_string(),
            vec![display(Protocol::Vnc, 5900), Target::Console],
        );

        app.on_key(
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            &Config::default(),
        );

        assert_eq!(app.popup, None);
        assert_eq!(app.take_pending_connection(), None);
    }

    #[test]
    fn a_single_target_is_opened_at_once() {
        let mut app = App::new(true);

        app.show_targets(
            "lxc:///system".to_string(),
            "runner".to_string(),
            vec![Target::Console],
        );

        assert_eq!(app.popup, None);
        assert!(matches!(
            app.take_pending_connection(),
            Some(Connection {
                target: Target::Console,
                ..
            })
        ));
    }

    #[test]
    fn a_domain_without_a_target_says_so() {
        let mut app = App::new(true);

        app.show_targets("test:///default".to_string(), "web".to_string(), Vec::new());

        assert!(matches!(app.popup, Some(Popup::ConnectFailed { .. })));
        assert_eq!(app.take_pending_connection(), None);
        assert_eq!(
            app.events[0].detail.as_deref(),
            Some("no VNC or SPICE port and no console to connect to")
        );
    }

    #[test]
    fn a_failed_connection_does_not_replace_an_open_popup() {
        let mut app = App::new(true);
        app.popup = Some(Popup::Help);

        app.connect_failed(
            "test:///default",
            "web".to_string(),
            "the viewer ended".to_string(),
        );

        assert_eq!(app.popup, Some(Popup::Help));
        assert_eq!(app.events[0].detail.as_deref(), Some("the viewer ended"));

        app.on_key(
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            &Config::default(),
        );
        assert_eq!(app.popup, None);
    }

    #[test]
    fn the_wheel_scrolls_the_inspect_popup_and_not_the_list_under_it() {
        let wheel = |kind| MouseEvent {
            kind,
            column: 0,
            row: 0,
            modifiers: KeyModifiers::NONE,
        };
        let mut app = app_with(vec![domain("web", 1, None), domain("db", 1, None)]);
        app.on_mouse(wheel(MouseEventKind::ScrollDown));
        assert_eq!(app.selected, 1);

        app.show_inspect(
            "test:///default".to_string(),
            "db".to_string(),
            "<domain/>".to_string(),
        );
        app.on_mouse(wheel(MouseEventKind::ScrollDown));
        assert_eq!(app.inspect_scroll, 1);
        app.on_mouse(wheel(MouseEventKind::ScrollUp));
        assert_eq!(app.inspect_scroll, 0);

        app.popup = Some(Popup::Help);
        app.on_mouse(wheel(MouseEventKind::ScrollUp));
        assert_eq!(app.selected, 1);
    }

    fn mouse(kind: MouseEventKind, row: u16, column: u16) -> MouseEvent {
        MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        }
    }

    #[test]
    fn a_drag_sets_the_size_from_where_it_started() {
        let mut app = App::new(false);
        app.drawn_sizes.list = Some(100);
        app.grab(Divider::Columns, 5, 101);

        let drag = MouseEventKind::Drag(MouseButton::Left);
        app.on_mouse(mouse(drag, 5, 91));
        assert_eq!(app.sizes.list, Some(90));
        // The next frame draws the new size, and the drag still counts from
        // its start.
        app.drawn_sizes.list = Some(90);
        app.on_mouse(mouse(drag, 9, 111));
        assert_eq!(app.sizes.list, Some(110));

        app.on_mouse(mouse(MouseEventKind::Up(MouseButton::Left), 9, 111));
        app.on_mouse(mouse(drag, 9, 50));
        assert_eq!(app.sizes.list, Some(110), "the button is up");
    }

    #[test]
    fn the_keys_resize_the_panels_and_reset_them() {
        let mut app = App::new(false);
        let config = Config::default();
        app.drawn_sizes = Sizes {
            list: Some(100),
            top: Some(10),
            events: Some(5),
            chart_column: Some(80),
            chart_row: Some(14),
        };

        for (pressed, list, top) in [
            ('>', Some(102), None),
            ('<', Some(98), None),
            (']', Some(98), Some(11)),
            ('[', Some(98), Some(9)),
        ] {
            app.on_key(key(pressed), &config);
            assert_eq!((app.sizes.list, app.sizes.top), (list, top), "{pressed}");
        }
        // The rows of the events are only fixed once the mouse set them.
        app.on_key(key('='), &config);
        assert_eq!((app.events_height, app.sizes.events), (8, None));
        app.sizes.events = Some(5);
        app.on_key(key('='), &config);
        assert_eq!(app.sizes.events, Some(6));

        app.on_key(key('r'), &config);
        assert_eq!(app.sizes, Sizes::default());
        assert_eq!(app.events_height, 7);
    }
}
