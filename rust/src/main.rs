// ABOUTME: Entry point for the libvirt-top binary.
// ABOUTME: Runs the headless report or the interactive TUI.

use std::collections::HashMap;
use std::io::{IsTerminal, Stdout};
use std::path::PathBuf;
use std::process::ExitCode;
use std::thread::sleep;
use std::time::Duration;

use anyhow::{Result, anyhow};
use clap::Parser;
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event, KeyEventKind, MouseButton, MouseEventKind,
};
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::layout::Rect;

use libvirt_top::Cli;
use libvirt_top::app::App;
use libvirt_top::config::Config;
use libvirt_top::connect::{self, Target, Viewers};
use libvirt_top::containers;
use libvirt_top::events::{self, EventSource};
use libvirt_top::format;
use libvirt_top::host::HostSource;
use libvirt_top::libvirt::LibvirtSource;
use libvirt_top::model::{Answer, Message, Samplers, merge_host};
use libvirt_top::record;
use libvirt_top::sample::{DomainKind, Sample};
use libvirt_top::uri;

fn main() -> ExitCode {
    let cli = Cli::parse();

    match run(&cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("libvirt-top: {error:#}");
            ExitCode::FAILURE
        }
    }
}

/// Read the configuration, then run the headless report or the TUI.
fn run(cli: &Cli) -> Result<()> {
    if cli.incident_report {
        let from = cli.from_ms.unwrap_or(0);
        let to = cli.to_ms.unwrap_or(u64::MAX);
        if from > to {
            return Err(anyhow!("--from-ms must not be later than --to-ms"));
        }
        let path = cli.replay.as_ref().expect("clap requires --replay");
        let samples = record::read(path).map_err(|error| anyhow!("{}: {error}", path.display()))?;
        let report = libvirt_top::incident::summarize(&samples, from..=to);
        if cli.json {
            println!("{}", serde_json::to_string(&report)?);
        } else {
            print!("{}", report.render());
        }
        return Ok(());
    }

    let path = match &cli.config {
        Some(path) => path.clone(),
        None => default_config_path()?,
    };
    let config =
        Config::load_or_create(&path).map_err(|error| anyhow!("{}: {error}", path.display()))?;

    // The flag and the configuration file say the same, and the flag wins
    // when it is given.
    let guest_meminfo = cli.guest_meminfo || config.guest_meminfo;
    if guest_meminfo {
        if !cli.rw {
            return Err(anyhow!(
                "guest_meminfo needs a read-write connection: use --rw"
            ));
        }
        if cli.once || cli.json || cli.prometheus || cli.replay.is_some() {
            return Err(anyhow!("guest_meminfo only works in the TUI"));
        }
    }

    let mut uris = cli.connect.clone();
    // A replay opens no connection, so it does not look for containers.
    if uris.is_empty() {
        uris = containers::default_uris(&config.uri, |uri| {
            cli.replay.is_none() && containers::has_domains(uri)
        });
    }
    // The same host twice would be sampled twice and shown twice.
    let mut seen = std::collections::HashSet::new();
    uris.retain(|uri| seen.insert(uri.clone()));

    let interval = cli.interval.unwrap_or(config.interval_ms);

    if cli.prometheus {
        prometheus(&uris, interval)
    } else if cli.once || cli.json {
        match &cli.replay {
            Some(path) => replayed(path, cli.json),
            None => {
                let recorder = match &cli.record {
                    Some(path) => Some(
                        record::Recorder::create(path)
                            .map_err(|error| anyhow!("{}: {error}", path.display()))?,
                    ),
                    None => None,
                };
                headless(&uris, interval, cli.rw, cli.json, recorder)
            }
        }
    } else {
        interactive(
            &uris,
            interval,
            cli.rw,
            GuestMeminfo {
                enabled: guest_meminfo,
                interval_ms: config.guest_meminfo_ms,
            },
            &config,
            cli.record.clone(),
            cli.replay.clone(),
        )
    }
}

/// The configuration file in the XDG configuration directory.
fn default_config_path() -> Result<PathBuf> {
    let dirs = directories::ProjectDirs::from("", "", "libvirt-top").ok_or_else(|| {
        anyhow!("no configuration directory found; set XDG_CONFIG_HOME or pass --config")
    })?;
    Ok(dirs.config_dir().join("config.toml"))
}

/// Print the latest sample of every host in a recording.
fn replayed(path: &std::path::Path, json: bool) -> Result<()> {
    let samples = record::read(path).map_err(|error| anyhow!("{}: {error}", path.display()))?;
    if samples.is_empty() {
        return Err(anyhow!("{}: the recording has no samples", path.display()));
    }

    let mut latest: Vec<Sample> = Vec::new();
    let mut positions: HashMap<String, usize> = HashMap::new();
    for sample in samples {
        if let Some(&index) = positions.get(&sample.host.uri) {
            latest[index] = sample;
        } else {
            positions.insert(sample.host.uri.clone(), latest.len());
            latest.push(sample);
        }
    }

    if json {
        for sample in &latest {
            println!("{}", serde_json::to_string(sample)?);
        }
    } else {
        for sample in &latest {
            print!("{}", table(sample));
        }
    }
    Ok(())
}

/// Print the samples in the Prometheus text format.
fn prometheus(uris: &[String], interval: u64) -> Result<()> {
    let samples = collect(uris, interval, false)?;

    print!("{}", libvirt_top::prometheus::render(&samples));
    Ok(())
}

/// Sample every host twice `interval` apart so the rates are real.
fn collect(uris: &[String], interval: u64, read_write: bool) -> Result<Vec<Sample>> {
    let mut samples = Vec::new();

    for (uri, label) in uris.iter().zip(uri::connection_labels(uris)) {
        let mut source = LibvirtSource::open(uri, read_write)?;
        // The numbers of the host are only ours when the host is this
        // machine.
        let mut host = uri::is_local(uri).then(HostSource::new);
        if let Some(host) = host.as_mut() {
            // The CPU use of the host needs two readings, so the first one is
            // only there to be compared with the second.
            let _ = host.sample();
        }

        source.sample()?;
        sleep(Duration::from_millis(interval));
        let mut sample = source.sample()?;
        sample.host.uri = label;
        if let Some(host) = host.as_mut() {
            merge_host(&mut sample, &host.sample());
        }
        samples.push(sample);
    }

    Ok(samples)
}

/// Sample the hosts and print the result.
fn headless(
    uris: &[String],
    interval: u64,
    read_write: bool,
    json: bool,
    mut recorder: Option<record::Recorder>,
) -> Result<()> {
    let samples = collect(uris, interval, read_write)?;

    if let Some(recorder) = recorder.as_mut() {
        for sample in &samples {
            recorder
                .write(sample)
                .map_err(|error| anyhow!("recording failed: {error}"))?;
        }
    }

    if json {
        // One object per host, one per line.
        for sample in &samples {
            println!("{}", serde_json::to_string(sample)?);
        }
    } else {
        for sample in &samples {
            print!("{}", table(sample));
        }
    }

    for sample in &samples {
        for error in &sample.errors {
            match &error.domain {
                Some(domain) => eprintln!("libvirt-top: {domain}: {}", error.message),
                None => eprintln!("libvirt-top: {}", error.message),
            }
        }
    }
    Ok(())
}

/// Run the TUI until the user quits.
fn interactive(
    uris: &[String],
    interval: u64,
    read_write: bool,
    guest_meminfo: GuestMeminfo,
    config: &Config,
    record: Option<PathBuf>,
    replay: Option<PathBuf>,
) -> Result<()> {
    if !std::io::stdout().is_terminal() {
        return Err(anyhow!(
            "the TUI needs a terminal; use --once for a headless report"
        ));
    }

    install_panic_hook();
    let mut terminal = setup_terminal()?;
    let result = run_ui(
        &mut terminal,
        UiOptions {
            uris,
            interval,
            read_write,
            guest_meminfo,
            config,
            record,
            replay,
        },
    );
    restore_terminal(&mut terminal)?;
    result
}

/// What the TUI needs to know from the command line and the configuration.
struct UiOptions<'a> {
    /// The hosts to sample.
    uris: &'a [String],
    /// The update interval in milliseconds.
    interval: u64,
    /// Whether the connection can run lifecycle commands.
    read_write: bool,
    /// Whether inspecting a VM also reads its /proc/meminfo, and how often
    /// the VMs on the screen are read without that.
    guest_meminfo: GuestMeminfo,
    /// The colours and the keymap.
    config: &'a Config,
    /// Where to write the samples, if anywhere.
    record: Option<PathBuf>,
    /// What to replay instead of sampling, if anything.
    replay: Option<PathBuf>,
}

/// Whether the guest meminfo is read, and how often.
#[derive(Debug, Clone, Copy)]
struct GuestMeminfo {
    /// Whether it is read at all.
    enabled: bool,
    /// How often the VMs on the screen are read, in milliseconds.
    interval_ms: u64,
}

/// Give the terminal back to the shell, even when libvirt-top panics.
fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = disable_raw_mode();
        let _ = execute!(std::io::stdout(), LeaveAlternateScreen, DisableMouseCapture);
        previous(info);
    }));
}

/// Put the terminal in the mode the TUI needs.
///
/// When a step fails, the terminal is put back the way it was, so the shell
/// is still usable.
fn enter_tui() -> Result<()> {
    enable_raw_mode()?;
    if let Err(error) = execute!(std::io::stdout(), EnterAlternateScreen, EnableMouseCapture) {
        let _ = disable_raw_mode();
        return Err(error.into());
    }
    Ok(())
}

/// Take the terminal over for the TUI.
fn setup_terminal() -> Result<Terminal<CrosstermBackend<Stdout>>> {
    enter_tui()?;
    match Terminal::new(CrosstermBackend::new(std::io::stdout())) {
        Ok(terminal) => Ok(terminal),
        Err(error) => {
            let _ = disable_raw_mode();
            let _ = execute!(std::io::stdout(), LeaveAlternateScreen, DisableMouseCapture);
            Err(error.into())
        }
    }
}

/// Give the terminal back to the shell.
fn restore_terminal(terminal: &mut Terminal<CrosstermBackend<Stdout>>) -> Result<()> {
    disable_raw_mode()?;
    execute!(
        terminal.backend_mut(),
        LeaveAlternateScreen,
        DisableMouseCapture
    )?;
    terminal.show_cursor()?;
    Ok(())
}

/// The draw loop: samples come in, keys come in, the screen is drawn.
fn run_ui(terminal: &mut Terminal<CrosstermBackend<Stdout>>, options: UiOptions<'_>) -> Result<()> {
    let UiOptions {
        uris,
        interval,
        read_write,
        guest_meminfo,
        config,
        record,
        replay,
    } = options;

    let mut samplers = match &replay {
        Some(path) => {
            let samples =
                record::read(path).map_err(|error| anyhow!("{}: {error}", path.display()))?;
            Samplers::replay(samples, Duration::from_millis(interval))
        }
        None => Samplers::start(
            uris,
            read_write,
            Duration::from_millis(interval),
            record.as_deref(),
        ),
    };
    let mut app = App::new(read_write);
    app.guest_meminfo_enabled = guest_meminfo.enabled;
    app.meminfo_interval = Duration::from_millis(guest_meminfo.interval_ms);
    // A replay has no host to listen to.
    let events = if replay.is_some() {
        None
    } else {
        match EventSource::start(uris) {
            Ok(source) => Some(source),
            Err(error) => {
                app.apply_event(events::error_event(
                    "",
                    "events",
                    &error.to_string(),
                    events::now_ms(),
                ));
                None
            }
        }
    };
    let viewers = Viewers::default();
    let mut mouse_captured = true;
    // Set after a sample, so the VMs on the screen are asked about once per
    // tick, and only when the screen has been drawn once.
    let mut ask_for_meminfo = false;
    // Set by a resize, so the frame that follows is laid out for the new size
    // at once, rather than when the next sample or key comes in.
    let mut resized = false;

    loop {
        while let Some(message) = samplers.try_recv() {
            match message {
                Message::Sample(sample) => {
                    app.apply_sample(sample.clone());
                    ask_for_meminfo = true;
                    if let Err(error) = samplers.record(&sample) {
                        app.apply_event(events::error_event(
                            &sample.host.uri,
                            "record",
                            &error.to_string(),
                            events::now_ms(),
                        ));
                    }
                }
                Message::Failed(error) => {
                    app.apply_event(events::error_event("", "sample", &error, events::now_ms()));
                }
                Message::Answer(Answer::ActionDone {
                    host,
                    label,
                    result,
                    ..
                }) => {
                    if let Err(error) = result {
                        app.apply_event(events::error_event(
                            &host,
                            &label,
                            &error,
                            events::now_ms(),
                        ));
                    }
                }
                Message::Answer(Answer::Xml {
                    host, domain, xml, ..
                }) => match xml {
                    Ok(xml) => app.show_inspect(host, domain, xml),
                    Err(error) => app.apply_event(events::error_event(
                        &host,
                        &domain,
                        &error,
                        events::now_ms(),
                    )),
                },
                Message::Answer(Answer::Targets {
                    host,
                    domain,
                    targets,
                }) => match targets {
                    Ok(targets) => app.show_targets(host, domain, targets),
                    Err(error) => app.connect_failed(&host, domain, error),
                },
                Message::Answer(Answer::Interfaces {
                    host,
                    domain,
                    uuid,
                    addresses,
                    ..
                }) => match addresses {
                    Ok(addresses) => app.show_addresses(&host, &domain, uuid, addresses),
                    // The agent often refuses the command, so the reason is
                    // logged once and the row keeps its MAC.
                    Err(error) => app.address_failure(&host, domain, error),
                },
                Message::Answer(Answer::Guest {
                    host,
                    domain,
                    guest,
                    ..
                }) => match guest {
                    Ok(guest) => app.show_guest(&host, domain, guest),
                    Err(error) => app.apply_event(events::error_event(
                        &host,
                        &domain,
                        &error,
                        events::now_ms(),
                    )),
                },
                Message::Answer(Answer::MemInfo {
                    host,
                    domain,
                    uuid,
                    meminfo,
                    ..
                }) => match meminfo {
                    Ok(meminfo) => app.show_meminfo(&host, uuid, domain, meminfo),
                    Err(error) => app.log_meminfo_error(&host, &domain, &error),
                },
            }
        }

        if let Some(source) = &events {
            while let Some(event) = source.try_recv() {
                app.apply_event(event);
            }
        }

        while let Some(failure) = viewers.try_recv() {
            app.connect_failed(&failure.host, failure.domain, failure.reason);
        }

        if app.redraw {
            libvirt_top::ui::clear_screen(terminal)?;
            app.redraw = false;
        }
        terminal.draw(|frame| libvirt_top::ui::draw(frame, &mut app, config))?;

        if app.mouse != mouse_captured {
            if app.mouse {
                execute!(terminal.backend_mut(), EnableMouseCapture)?;
            } else {
                execute!(terminal.backend_mut(), DisableMouseCapture)?;
            }
            mouse_captured = app.mouse;
        }

        if event::poll(Duration::from_millis(50))? {
            let mut event = event::read()?;
            // A drag sends an event for every cell. Only the last of the ones
            // that wait is drawn, so the border keeps up with the mouse.
            let mut next = None;
            while is_drag(&event) && next.is_none() && event::poll(Duration::ZERO)? {
                match event::read()? {
                    later if is_drag(&later) => event = later,
                    other => next = Some(other),
                }
            }
            for event in std::iter::once(event).chain(next) {
                match event {
                    Event::Key(key) if key.kind == KeyEventKind::Press => app.on_key(key, config),
                    Event::Mouse(mouse) => {
                        if mouse.kind == MouseEventKind::Down(MouseButton::Left) {
                            select_at(&mut app, terminal, mouse.row, mouse.column);
                        }
                        app.on_mouse(mouse);
                    }
                    Event::Resize(..) => resized = true,
                    _ => {}
                }
            }
        }

        // A new size is drawn at once, rather than waited for until a sample
        // or a key comes in, so the panels do not keep the boxes of the old
        // size. Ratatui reads the size itself before each draw.
        if resized {
            resized = false;
            continue;
        }

        // The draw above set the rows the VM list has, so the VMs on the
        // screen are asked about from this tick.
        if ask_for_meminfo {
            ask_for_meminfo = false;
            app.request_meminfo_for_screen(app.visible_rows);
        }

        while let Some(request) = app.take_pending_request() {
            samplers.request(request);
        }

        if let Some(connection) = app.take_pending_connection()
            && let Some(uri) = samplers.uri(&connection.host)
        {
            match connection.target {
                Target::Display(display) => {
                    viewers.open(uri, connection.host, connection.domain, display);
                }
                Target::Console => {
                    // The console needs the terminal, so the TUI makes room.
                    restore_terminal(terminal)?;
                    let result = connect::run_console(uri, &connection.domain);
                    enter_tui()?;
                    mouse_captured = true;
                    app.redraw = true;
                    if let Err(reason) = result {
                        app.connect_failed(&connection.host, connection.domain, reason);
                    }
                }
            }
        }

        if app.quit {
            break;
        }
    }

    Ok(())
}

/// Whether an event is the mouse that moves with its button down.
fn is_drag(event: &Event) -> bool {
    matches!(event, Event::Mouse(mouse) if matches!(mouse.kind, MouseEventKind::Drag(_)))
}

/// Select the panel and the row under the mouse.
fn select_at(app: &mut App, terminal: &Terminal<CrosstermBackend<Stdout>>, row: u16, column: u16) {
    let Ok(size) = terminal.size() else {
        return;
    };
    let area = Rect::new(0, 0, size.width, size.height);
    let panels = libvirt_top::ui::panels_of(app, area);
    libvirt_top::ui::select_at(app, &panels, row, column);
}

/// Render one sample as a plain aligned table.
fn table(sample: &Sample) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "{}: {} CPUs, {} RAM, interval {} ms\n",
        sample.host.uri,
        sample.host.cpus,
        format::bytes(sample.host.memory_bytes),
        sample.interval_ms,
    ));
    out.push_str(&format!(
        "{:12} {:9} {:>5} {:>6} {:>18} {:>15} {:>15}\n",
        "NAME", "STATE", "VCPUS", "CPU%", "MEM", "DISK R/W", "NET RX/TX"
    ));
    for domain in &sample.domains {
        let mark = match domain.kind {
            DomainKind::Vm => "",
            DomainKind::Container => libvirt_top::ui::CONTAINER_MARK,
        };
        out.push_str(&format!(
            "{:12} {:9} {:>5} {:>6} {:>18} {:>15} {:>15}\n",
            format!("{}{mark}", domain.name),
            domain.state.as_str(),
            domain.vcpus,
            format::percent(domain.cpu.percent),
            format::pair(domain.memory.used_bytes, domain.memory.max_bytes),
            format!(
                "{}/{}",
                format::rate(domain.disk.read_per_s),
                format::rate(domain.disk.write_per_s)
            ),
            format!(
                "{}/{}",
                format::rate(domain.net.rx_per_s),
                format::rate(domain.net.tx_per_s)
            ),
        ));
    }
    out
}
