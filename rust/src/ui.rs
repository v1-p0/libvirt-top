// ABOUTME: Drawing the TUI with ratatui.
// ABOUTME: The layout follows oxker: header, VM table, charts, events.

use ratatui::backend::Backend;
use ratatui::layout::{Alignment, Constraint, Flex, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::symbols::Marker;
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{
    Axis, Block, BorderType, Borders, Cell, Chart, Clear, Dataset, GraphType, Paragraph, Row,
    Table, TableState, Wrap,
};
use ratatui::{Frame, Terminal, buffer::Buffer};

use crate::actions::{Action, Run};
use crate::app::{App, Divider, Panel, Popup, Sizes, SortDirection, SortKey};
use crate::config::Config;
use crate::connect::Target;
use crate::events;
use crate::format;
use crate::guest::{self, Address};
use crate::history::{History, Metric};
use crate::sample::{DiskStats, Domain, DomainKind, DomainState, InterfaceStats, Memory, OsFamily};
use crate::uri;

/// The areas of the panels on the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Panels {
    /// The VM list.
    pub vms: Rect,
    /// The events panel.
    pub events: Rect,
    /// The row of charts.
    pub charts: Rect,
    /// The disks and interfaces of the selected domain.
    pub devices: Rect,
    /// Whether the screen is tall enough for a second row of charts.
    pub tall: bool,
    /// The list columns the panels were placed by, which are the ones of the
    /// frame before it in a draw and the app's in a click.
    fixed: [u16; 5],
}

/// Split the screen into the panels libvirt-top draws.
///
/// `events` is the lines the events panel shows, and none when it is not
/// drawn; `events_most` is the most rows it takes. `devices` is the rows the
/// devices table needs.
pub fn panels(
    area: Rect,
    events: u16,
    events_most: u16,
    vms: usize,
    devices: u16,
    fixed: [u16; 5],
) -> Panels {
    let sizes = Sizes::default();
    sized_panels(area, (events, events_most), vms, devices, fixed, &sizes)
}

/// The panels of the app on a screen, with the sizes the user gave them.
pub fn panels_of(app: &App, area: Rect) -> Panels {
    let width = right_width(area.width, app.list_widths, &app.sizes);
    sized_panels(
        area,
        (events_rows(app, width), app.events_height),
        app.visible_domains().len(),
        app.devices_rows,
        app.list_widths,
        &app.sizes,
    )
}

/// The panels, where a size in `sizes` goes before the one of the content.
///
/// Every panel keeps its border and a line, whatever the sizes say.
fn sized_panels(
    area: Rect,
    (events, events_most): (u16, u16),
    vms: usize,
    devices: u16,
    fixed: [u16; 5],
    sizes: &Sizes,
) -> Panels {
    // The body keeps the header and the bottom line of the screen.
    let top = Rect {
        x: area.x,
        y: area.y + 1,
        width: area.width,
        height: area.height.saturating_sub(2),
    };

    // Every row is placed here rather than by a layout, since a `Min`
    // fixes the size it gives under `Flex::Legacy` and would leave a part of
    // the screen nothing.
    //
    // The VM list is at the top left. Beside it are the events panel and the
    // devices table. The charts have the whole width under them, and every
    // row those leave.
    let right_width = right_width(top.width, fixed, sizes);
    let left_width = top.width.saturating_sub(COLUMN_SPACING + right_width);
    let columns = Layout::horizontal([
        Constraint::Length(left_width.max(20.min(top.width))),
        Constraint::Length(COLUMN_SPACING),
        Constraint::Length(right_width),
    ])
    .split(top);

    // The list cannot be drawn shorter than its border, its headings, the
    // blank line under them and one VM. The VMs run from below the blank line
    // to the row above the closing border.
    let list_box = 2 + TABLE_HEADING_ROWS + 1;
    let one_vm = list_box + 2;
    // Every VM takes a row, and the selected one a second for its memory.
    let wanted_vms = list_box + vms.max(1) as u16 + 1;
    // The events panel is as tall as its lines and its border, so a single
    // event does not take the column, and no taller than `-` and `=` set it.
    // It keeps its border and a line however far it is shrunk.
    let events_wanted = if events > 0 {
        match sizes.events {
            Some(height) => height.max(3),
            None => events.saturating_add(2).min(events_most.max(3)),
        }
    } else {
        0
    };
    // The top is as tall as the taller of its columns. The charts have two
    // rows when the screen is tall enough; on a shorter one there is a single
    // row of charts, which keeps at least half of the screen.
    let tall = top.height > TALL_ROWS;
    let wanted = wanted_vms.max(events_wanted.saturating_add(devices));
    let charts_floor = if tall { 2 * CHART_FLOOR } else { CHART_FLOOR };
    let top_height = if let Some(height) = sizes.top {
        height
            .max(one_vm)
            .min(top.height.saturating_sub(charts_floor))
    } else if tall {
        wanted.min(top.height.saturating_sub(charts_floor))
    } else {
        wanted.min((top.height / 2).max(one_vm)).min(top.height)
    };

    // The devices table has the rows the events panel leaves, and gives way
    // on a screen too short for both.
    let right = columns[2];
    let events_height = if sizes.events.is_some() && events > 0 {
        events_wanted.min(top_height.saturating_sub(TABLE_FRAME_ROWS))
    } else {
        events_wanted.min(top_height)
    };

    Panels {
        vms: Rect {
            height: top_height,
            ..columns[0]
        },
        events: Rect {
            height: events_height,
            ..right
        },
        charts: Rect {
            y: top.y + top_height,
            height: top.height - top_height,
            ..top
        },
        devices: Rect {
            y: right.y + events_height,
            height: top_height - events_height,
            ..right
        },
        tall,
        fixed,
    }
}

/// The width of the column beside the VM list.
///
/// It has the width its readings need, and gives way first on a narrow screen
/// so the list keeps the width of its table. It stops at its own narrowest:
/// the list is cut then, and its columns share the cut.
fn right_width(width: u16, fixed: [u16; 5], sizes: &Sizes) -> u16 {
    if let Some(list) = sizes.list {
        return width
            .saturating_sub(list.saturating_add(COLUMN_SPACING))
            .max(MIN_COLUMN_WIDTH)
            .min(width.saturating_sub(MIN_COLUMN_WIDTH + COLUMN_SPACING));
    }
    let list = table_needs(list_minimums(fixed));
    RIGHT_WIDTH
        .min(width.saturating_sub(list + COLUMN_SPACING))
        .max(MIN_READINGS_WIDTH.min(width.saturating_sub(20 + COLUMN_SPACING)))
}

/// The VM row under a screen row, if the position is inside the VM list.
///
/// The first line of the list is the border, then the column headings and the
/// blank line under them, and every VM takes a line. The one on row `selected` takes
/// a second line for its memory breakdown.
pub fn row_at(area: Rect, row: u16, selected: usize) -> Option<usize> {
    let first = 2 + TABLE_HEADING_ROWS;
    if row < area.y + first || row >= area.y + area.height - 1 {
        return None;
    }
    let line = (row - area.y - first) as usize;
    Some(if line > selected { line - 1 } else { line })
}

/// The column whose heading is under a screen position, if there is one.
///
/// The blank cell after a column belongs to it, so there is no gap between two
/// headings where a click does nothing.
fn heading_at(panels: &Panels, row: u16, column: u16) -> Option<SortKey> {
    let area = panels.vms;
    if row != area.y + 1 || column + 1 >= area.right() {
        return None;
    }
    // The border and the mark of the selection come before the first column.
    let mut start = area.x + 3;
    if column < start {
        return None;
    }
    let widths = list_widths(area.width, panels.fixed);
    SortKey::COLUMNS
        .into_iter()
        .zip(widths)
        .find_map(|(key, width)| {
            start += width + COLUMN_SPACING;
            (column < start).then_some(key)
        })
}

/// The line of the text under a screen row, if the row is inside the border
/// of a popup.
fn line_at(area: Rect, row: u16) -> Option<usize> {
    if row < area.y + 1 || row + 1 >= area.y + area.height {
        return None;
    }
    Some((row - area.y - 1) as usize)
}

/// Whether a screen position is inside an area.
pub fn in_area(area: Rect, row: u16, column: u16) -> bool {
    row >= area.y && row < area.y + area.height && column >= area.x && column < area.x + area.width
}

/// Select the panel and the row under the mouse.
///
/// A click on a heading sorts by its column, and one on the same heading again
/// turns the list around. A click on a VM opens its commands, and a click while a popup is open only
/// acts on the popup. A click on a border between two panels takes hold of it.
pub fn select_at(app: &mut App, panels: &Panels, row: u16, column: u16) {
    if app.popup.is_some() {
        click_popup(app, row, column);
        return;
    }
    if let Some(divider) = divider_at(app, panels, row, column) {
        app.grab(divider, row, column);
        // The border of the events panel still selects the panel.
        if in_area(panels.events, row, column) {
            app.panel = Panel::Events;
        }
        return;
    }
    if let Some(key) = heading_at(panels, row, column) {
        app.sort_by(key);
        app.panel = Panel::Vms;
    } else if in_area(panels.vms, row, column) {
        let index = row_at(panels.vms, row, app.selected - app.vm_offset())
            .map(|index| app.vm_offset() + index)
            .filter(|index| *index < app.visible_domains().len());
        if let Some(index) = index {
            app.select_row(index);
            app.panel = Panel::Vms;
            app.open_commands();
        }
    } else if in_area(panels.events, row, column) {
        app.panel = Panel::Events;
    }
}

/// Act on a click while a popup is open.
///
/// A click beside the popup closes it, and so does one on a popup that has
/// nothing to pick.
fn click_popup(app: &mut App, row: u16, column: u16) {
    let Some(area) = app.popup_area else {
        return;
    };
    if !in_area(area, row, column) {
        app.popup = None;
        return;
    }
    // The line of the text under the click, counted from both ends.
    let line = line_at(area, row);
    let from_end = (area.bottom() - 1 - row) as usize;
    match &app.popup {
        Some(Popup::Help | Popup::ConnectFailed { .. }) => app.popup = None,
        Some(Popup::Commands { .. }) => {
            let count = app.commands().len();
            match line.and_then(|line| line.checked_sub(PICKS_LINE)) {
                Some(index) if index < count => {
                    app.select_command(index);
                    app.run_selected_command();
                }
                _ if from_end == 1 => app.popup = None,
                _ => {}
            }
        }
        Some(Popup::Confirm { .. }) => match line {
            Some(CONFIRM_LINE) => app.confirm_action(),
            Some(line) if line == CONFIRM_LINE + 1 => app.popup = None,
            _ => {}
        },
        Some(Popup::Connect {
            targets, selected, ..
        }) => {
            let (count, selected) = (targets.len(), *selected);
            let target = line.and_then(|line| line.checked_sub(PICKS_LINE));
            match (target, from_end) {
                (Some(target), _) if target < count => app.pick_target(target),
                (_, 2) => app.pick_target(selected),
                (_, 1) => app.popup = None,
                _ => {}
            }
        }
        Some(Popup::Inspect { .. }) | None => {}
    }
}

/// Clear the screen, so the next draw writes every cell again.
///
/// `Terminal::clear` first asks the terminal where its cursor is, and fails
/// when the terminal does not answer in time. The screen is cleared by the
/// backend instead, which asks nothing, and the buffers are emptied so the
/// next draw is not a diff against what the screen showed.
pub fn clear_screen<B: Backend>(terminal: &mut Terminal<B>) -> Result<(), B::Error> {
    terminal.backend_mut().clear()?;
    // Swapping empties the buffer of the last frame, and the one it swaps in
    // is emptied after every draw.
    terminal.swap_buffers();
    Ok(())
}

/// Draw one frame of the UI.
pub fn draw(frame: &mut Frame, app: &mut App, config: &Config) {
    let area = frame.area();
    let rows = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(3 + TABLE_HEADING_ROWS + 2),
        // The filter and search bars.
        Constraint::Length(1),
    ])
    .split(area);
    let right_width = right_width(area.width, app.list_widths, &app.sizes);
    app.devices_rows = devices_rows(app, config, right_width);
    let panels = panels_of(app, area);
    let charts = chart_areas(panels.charts, panels.tall, &app.sizes);
    app.drawn_sizes = Sizes {
        list: Some(panels.vms.width),
        top: Some(panels.vms.height),
        events: Some(panels.events.height),
        chart_column: Some(charts[0][0].width),
        chart_row: Some(charts[0][0].height),
    };

    draw_header(frame, app, config, rows[0]);
    let list_widths = draw_vms(frame, app, config, panels.vms, panels.fixed);

    // A short screen has no rows to spare for the events panel, which is
    // then not drawn at all.
    if panels.events.height > 0 {
        draw_events(frame, app, config, panels.events);
    }
    draw_charts(frame, app, config, &charts);
    draw_devices(frame, app, config, panels.devices);
    draw_bottom(frame, app, config, rows[2]);

    // The widths the list measured are what the next frame lays the left
    // column out with, since the rows to measure are only known once they
    // are drawn.
    app.list_widths = list_widths;

    // A click needs to know where the popup is.
    app.popup_area = app.popup.as_ref().map(|popup| match popup {
        Popup::Help => draw_help(frame, config, area),
        Popup::Commands { .. } => draw_commands(frame, app, config, area),
        Popup::Confirm { action, domain, .. } => draw_confirm(frame, config, action, domain, area),
        Popup::Connect {
            domain,
            targets,
            selected,
            ..
        } => draw_connect(frame, config, domain, targets, *selected, area),
        Popup::ConnectFailed { domain, reason } => {
            draw_connect_failed(frame, config, domain, reason, area)
        }
        Popup::Inspect { domain, xml, .. } => draw_inspect(frame, app, config, domain, xml, area),
    });
}

/// The parts of the devices table: the memory of the selected domain, then its
/// disks and its interfaces.
fn device_parts(app: &App, config: &Config) -> (Option<Parts>, Vec<Parts>) {
    let mut table: Vec<Parts> = Vec::new();
    let mut memory = None;
    if let Some(entry) = app.selected_entry() {
        let domain = entry.domain;
        let reported = &domain.memory;
        if reported.total_bytes.is_some()
            || reported.free_bytes.is_some()
            || reported.cache_bytes.is_some()
            || reported.available_bytes.is_some()
        {
            let used = match (
                reported.total_bytes,
                reported.free_bytes,
                reported.cache_bytes,
            ) {
                (Some(total), Some(free), Some(cache)) => {
                    Some(total.saturating_sub(free).saturating_sub(cache))
                }
                _ => None,
            };
            memory = Some(memory_parts(reported, used, config));
        }
        for disk in &domain.disks {
            table.push(disk_parts(disk, config));
        }

        let addresses = app.addresses(entry.host, &domain.uuid).unwrap_or_default();
        for (position, interface) in domain.interfaces.iter().enumerate() {
            let name = interface.name.as_deref().unwrap_or_default();
            let address = guest::interface_address(addresses, name, position).filter(|address| {
                // A positional match must not borrow a different host
                // interface's address when this one has no lease or ARP entry.
                address.interface == interface.name
                    || !domain
                        .interfaces
                        .iter()
                        .any(|nic| nic.name == address.interface)
            });
            table.push(interface_parts(interface, address, config));
        }
    }
    if table.is_empty() && memory.is_none() {
        table.push(Parts {
            readings: vec![Line::from("no disks or interfaces")],
            ..Parts::default()
        });
    }
    (memory, table)
}

/// The widths of the columns of the devices table in a panel of `width`.
fn device_widths(memory: &Option<Parts>, table: &[Parts], width: u16) -> [u16; 3] {
    // The name, the size and the readings are as wide as their text, and the
    // columns take the room the panel has in the order of what they say
    // about the VM: the name of a disk or an interface first, then its
    // address or size, then its readings. Through that order the columns
    // take their cells, so a narrow panel drops the size and then shortens
    // the readings rather than cutting the name of the part.
    let every: Vec<&Parts> = memory.iter().chain(table).collect();
    let widest = |text: fn(&Parts) -> usize| {
        every
            .iter()
            .map(|part| text(part) as u16)
            .chain(std::iter::once(4))
            .max()
            .unwrap_or(4)
    };
    let name_wants = widest(|part| part.name.chars().count()) + 1;
    let size_wants = widest(|part| {
        part.size
            .iter()
            .map(|line| line.chars().count())
            .max()
            .unwrap_or(0)
    }) + 2;
    let readings_want = widest(|part| {
        let readings: usize = part.readings.iter().map(|line| line.width() + 1).sum();
        readings.saturating_sub(1)
    }) + 2;
    // The border and a cell before the name take their cells, and the last
    // cell is left to the border.
    let table_columns = width.saturating_sub(2 + 1);
    // The size keeps its widest reading to the readings, so a long address
    // wraps in its column rather than cutting them; a MAC stays on a line.
    let one_reading = widest(|part| part.readings.iter().map(Line::width).max().unwrap_or(0)) + 2;
    let size_wants = size_wants.min(
        table_columns
            .saturating_sub(name_wants + one_reading)
            .max(MAC_WIDTH + 2),
    );
    let columns = columns_in(table_columns, [name_wants, size_wants, readings_want]);
    [columns[0], columns[1], columns[2].max(1)]
}

/// The rows the devices table needs in a panel of `width`: its border, its
/// headings and its parts, without a blank line.
fn devices_rows(app: &App, config: &Config, width: u16) -> u16 {
    let (memory, table) = device_parts(app, config);
    let widths = device_widths(&memory, &table, width);
    let parts: usize = memory
        .iter()
        .chain(&table)
        .map(|part| part.height(widths))
        .sum();
    parts as u16 + TABLE_FRAME_ROWS
}

/// The disks and interfaces of the selected domain, in one panel.
///
/// The panel is a table: the memory of the guest first, then one row per
/// disk and one per interface. A reading the guest did not report is left
/// out, rather than shown as a dash that takes the room of a number and says
/// less than nothing.
fn draw_devices(frame: &mut Frame, app: &App, config: &Config, area: Rect) {
    let entry = app.selected_entry();
    let domain_name = entry
        .map(|entry| entry.domain.name.clone())
        .unwrap_or_default();
    let header_style = Style::default()
        .fg(config.colors.color("header"))
        .add_modifier(Modifier::BOLD);
    let (memory, table) = device_parts(app, config);
    let widths = device_widths(&memory, &table, area.width);
    // The blank line under the headings is only for a panel with a row to
    // spare.
    let parts: usize = memory
        .iter()
        .chain(&table)
        .map(|part| part.height(widths))
        .sum();
    let dense = (area.height as usize) < parts + TABLE_FRAME_ROWS as usize + 1;
    let room = rows_of(area.height, dense);

    // The table takes no cell for a column without a width.
    let mut constraints = vec![Constraint::Length(widths[0])];
    if widths[1] > 0 {
        constraints.push(Constraint::Length(widths[1]));
    }
    constraints.push(Constraint::Length(widths[2]));

    // One blank line goes between one part and the next when the panel has
    // room for every part with them. The disks and the interfaces take their
    // rows first, and the memory, which comes before them, has the rows they
    // leave: on a short panel it loses its last readings rather than a part
    // of the VM.
    let count = table.len() + usize::from(memory.is_some());
    let gap = usize::from(parts + count.saturating_sub(1) <= room);
    let kept = parts_in(&table, widths, room, gap);
    let kept_rows: usize = kept.iter().map(|part| part.height(widths)).sum::<usize>()
        + gap * kept.len().saturating_sub(1);
    let memory_room = room.saturating_sub(kept_rows + gap * usize::from(!kept.is_empty()));

    let margin = gap as u16;
    let mut rows: Vec<Row> = Vec::new();
    if let Some(memory) = memory.filter(|_| memory_room > 0) {
        let row = memory.row(widths, memory_room, config);
        rows.push(if kept.is_empty() {
            row
        } else {
            row.bottom_margin(margin)
        });
    }
    let last = kept.len().saturating_sub(1);
    for (index, part) in kept.into_iter().enumerate() {
        let row = part.row(widths, usize::MAX, config);
        rows.push(if index == last {
            row
        } else {
            row.bottom_margin(margin)
        });
    }
    // The rows keep a cell before their name and around their size, so the
    // headings do too. The size has no heading of its own when the column is
    // gone.
    let mut heading = vec![" NAME"];
    if widths[1] > 0 {
        heading.push(" SIZE");
    }
    heading.push(" READINGS");
    let headings = Row::new(heading)
        .style(header_style)
        .bottom_margin(if dense { 0 } else { 1 });

    let table = Table::new(rows, constraints)
        .flex(Flex::Start)
        .header(headings)
        // The rows keep a cell between their columns themselves, so the
        // table takes every cell the panel has for them.
        .column_spacing(0)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(config.colors.color("dim")))
                .title(Span::styled(
                    format!(" disks and interfaces of {domain_name} "),
                    Style::default().fg(config.colors.color("header")),
                )),
        );

    frame.render_widget(table, area);
}

/// As many of the parts as `room` rows hold, `gap` blank lines between each.
///
/// A part never leaves half of itself at the foot of the panel: the part that
/// does not fit is left out with every part after it. A room too short even
/// for one part holds the first of them.
fn parts_in(table: &[Parts], widths: [u16; 3], room: usize, gap: usize) -> Vec<Parts> {
    let mut kept: Vec<Parts> = Vec::new();
    let mut used = 0usize;
    for part in table.iter().cloned() {
        let needed = used + part.height(widths) + gap * usize::from(!kept.is_empty());
        if needed > room {
            break;
        }
        used = needed;
        kept.push(part);
    }
    if kept.is_empty() {
        kept.extend(table.first().cloned());
    }
    kept
}

/// What each of three columns gets of `room` cells, when they want `wanted`.
///
/// The columns are given their cells in turn of the order they are in, so a
/// column that does not fit is left with none, rather than every column being
/// cut: the last column takes what is left, since it is the one that can be
/// read short.
fn columns_in(room: u16, wanted: [u16; 3]) -> [u16; 3] {
    let mut columns = [0; 3];
    let mut left = room;
    for (index, want) in wanted.iter().take(2).enumerate() {
        columns[index] = (*want).min(left);
        left -= columns[index];
    }
    columns[2] = left;
    columns
}

/// The rows a panel of `height` has for the rows of its table.
///
/// The border and the row of the headings take their rows, and a panel that
/// is not dense also the blank line under its headings.
fn rows_of(height: u16, dense: bool) -> usize {
    height.saturating_sub(TABLE_FRAME_ROWS + u16::from(!dense)) as usize
}

/// A label and a reading, in the colour of `colour`.
fn reading(label: &str, value: String, colour: Color) -> Span<'static> {
    Span::styled(format!("{label} {value}"), Style::default().fg(colour))
}

/// The memory the guest reports: its total, what is used and the rest.
///
/// The four readings go as many to a row as the column of the readings
/// holds: two make the rows of the VM list's make, and one fits a panel too
/// narrow for two.
fn memory_parts(memory: &Memory, used: Option<u64>, config: &Config) -> Parts {
    let label = Style::default().fg(config.colors.color("label"));
    let value = Style::default().fg(config.colors.color("value"));
    // The label is as wide as the longest of them ("avail") and the value as
    // the longest number, so the readings of two rows start in one column.
    let reading = |name: &str, number: String| {
        Line::from(vec![
            Span::styled(format!("{name:<6}"), label),
            Span::styled(format!("{number:<7}"), value),
        ])
    };
    Parts {
        name: "mem".to_string(),
        size: vec![format::bytes_short_or_dash(memory.total_bytes)],
        readings: vec![
            reading("used", format::bytes_short_or_dash(used)),
            reading("free", format::bytes_short_or_dash(memory.free_bytes)),
            reading("avail", format::bytes_short_or_dash(memory.available_bytes)),
            reading("cache", format::bytes_short_or_dash(memory.cache_bytes)),
        ],
    }
}

/// One row of the devices table before it is a row.
#[derive(Clone, Default)]
struct Parts {
    name: String,
    /// The lines of the size column: the size of a disk, or the address and
    /// the MAC of an interface.
    size: Vec<String>,
    /// The readings, each whole: a row puts as many of them on a line as
    /// the column holds, so a reading is never cut in two.
    readings: Vec<Line<'static>>,
}

impl Parts {
    /// The lines of the readings in a column of `readings` cells.
    ///
    /// The last cell before the border is left to it, and the first is the
    /// one the readings are set off from their column's edge.
    fn reading_lines(&self, readings: u16) -> Vec<String> {
        let room = (readings as usize).saturating_sub(2);
        let mut lines: Vec<String> = Vec::new();
        for reading in &self.readings {
            let text = reading.to_string();
            match lines.last_mut() {
                Some(line) if line.chars().count() + 1 + text.chars().count() <= room => {
                    line.push(' ');
                    line.push_str(&text);
                }
                _ => lines.push(text),
            }
        }
        lines.iter().map(|line| shortened(line, room)).collect()
    }

    /// The lines of the size in a column of `size` cells: a line wider than
    /// the column, such as an IPv6 address, goes on over the next one.
    fn size_lines(&self, size: u16) -> Vec<String> {
        let room = (size as usize).saturating_sub(2).max(1);
        self.size
            .iter()
            .flat_map(|line| wrapped(line, room))
            .collect()
    }

    /// The rows of the screen the part takes.
    fn height(&self, [_, size, readings]: [u16; 3]) -> usize {
        let size = if size > 0 {
            self.size_lines(size).len()
        } else {
            0
        };
        size.max(self.reading_lines(readings).len()).max(1)
    }

    /// The row, with a cell between each pair of columns. The table draws the
    /// columns edge to edge, so without the cells the readings would touch
    /// the size and the border.
    ///
    /// `widths` is what the table gives the columns, which on a narrow panel
    /// is less than the text asks for: every cell is cut to its own column,
    /// since a cell wider than its column is dropped rather than shortened.
    /// The size has no column when the panel is narrow, and the readings
    /// follow the name then. The row is at most `most` lines high, and keeps
    /// its first lines when it is cut.
    fn row(self, widths: [u16; 3], most: usize, config: &Config) -> Row<'static> {
        let height = self.height(widths).min(most).max(1);
        let [name, size_width, readings] = widths;
        let (name, size) = (name as usize, size_width as usize);
        let style = Style::default().fg(config.colors.color("value"));
        let cell = |lines: Vec<String>| {
            Cell::from(Text::from(
                lines
                    .into_iter()
                    .take(height)
                    .map(|line| Line::from(Span::styled(line, style)))
                    .collect::<Vec<_>>(),
            ))
        };
        let mut cells = vec![cell(vec![padded(&self.name, name)])];
        if size > 0 {
            cells.push(cell(
                self.size_lines(size_width)
                    .iter()
                    .map(|line| padded(line, size))
                    .collect(),
            ));
        }
        cells.push(cell(
            self.reading_lines(readings)
                .into_iter()
                .map(|line| format!(" {line} "))
                .collect(),
        ));
        Row::new(cells).height(height as u16)
    }
}

/// `text` as many of its cells as `room` holds, cut at a space when it has
/// one, and cut where the room ends when one of its phrases is wider than the
/// room on its own.
fn shortened(text: &str, room: usize) -> String {
    let head: String = text.chars().take(room).collect();
    if head.chars().count() == text.chars().count() {
        return head;
    }
    let head = head.trim_end();
    match head.rfind(' ') {
        Some(space) if !head[..space].trim_end().is_empty() => head[..space].trim_end().to_string(),
        _ => head.to_string(),
    }
}

/// `text` in lines of at most `room` cells, broken after the `:` or the `/`
/// nearest the end of a line, or where the room ends when it has neither.
fn wrapped(text: &str, room: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut rest: Vec<char> = text.chars().collect();
    while rest.len() > room {
        let cut = rest[..room]
            .iter()
            .rposition(|c| *c == ':' || *c == '/')
            .map_or(room, |at| at + 1);
        lines.push(rest.drain(..cut).collect());
    }
    lines.push(rest.into_iter().collect());
    lines
}

/// `text` in a cell of `width` cells, with a space in front of it and the
/// rest of the cell left blank.
///
/// The columns are given the width their text asks for, so the text of a cell
/// is not cut to it: a value cut short says the wrong number.
fn padded(text: &str, width: usize) -> String {
    let used = text.chars().count() + 1;
    format!(" {text}{}", " ".repeat(width.saturating_sub(used)))
}

fn disk_parts(disk: &DiskStats, config: &Config) -> Parts {
    Parts {
        name: disk.name.clone(),
        size: vec![format::pair_short(
            disk.allocation_bytes,
            disk.capacity_bytes.unwrap_or(0),
        )],
        readings: vec![Line::from(reading(
            "latency",
            format::millis(disk.write_latency_ms.or(disk.read_latency_ms)),
            config.colors.color("paused"),
        ))],
    }
}

/// One interface: its name, its address and MAC, and what it moved.
///
/// The host or guest address goes over the MAC in the size column.
fn interface_parts(interface: &InterfaceStats, address: Option<Address>, config: &Config) -> Parts {
    let address = address.map(|address| {
        format!(
            "{}/{}",
            address.address,
            address
                .prefix
                .map(|prefix| prefix.to_string())
                .unwrap_or_else(|| "-".to_string())
        )
    });
    // The IP says more about an interface than its MAC does, so it goes
    // first.
    let mut size: Vec<String> = address.into_iter().collect();
    size.push(interface.mac.as_deref().unwrap_or("-").to_string());
    Parts {
        name: interface.name.as_deref().unwrap_or("net").to_string(),
        size,
        readings: vec![Line::from(reading(
            "moved",
            format::pair_short(Some(interface.rx_bytes), interface.tx_bytes),
            config.colors.color("host"),
        ))],
    }
}

/// The areas of the charts: one or two rows of two.
///
/// The charts share the room in a grid of two by two: every chart gets half
/// of it, which is the width a y axis and a plot need at once, until the user
/// moves the borders between them. A short screen has room for one row of
/// them, and that row is CPU and memory, which say more about a VM than its
/// rates do.
fn chart_areas(area: Rect, tall: bool, sizes: &Sizes) -> Vec<[Rect; 2]> {
    let split = |size: Option<u16>, room: u16, least: u16| {
        size.unwrap_or(room.div_ceil(2))
            .max(least)
            .min(room.saturating_sub(least))
    };
    let left = split(sizes.chart_column, area.width, MIN_COLUMN_WIDTH);
    let row = |y: u16, height: u16| {
        [
            Rect {
                y,
                height,
                width: left,
                ..area
            },
            Rect {
                x: area.x + left,
                y,
                height,
                width: area.width - left,
            },
        ]
    };
    if tall && area.height >= 2 * CHART_FLOOR {
        let first = split(sizes.chart_row, area.height, CHART_FLOOR);
        vec![row(area.y, first), row(area.y + first, area.height - first)]
    } else {
        vec![row(area.y, area.height)]
    }
}

/// The divider under the mouse, if there is one.
///
/// Two panels that touch both have a border at their divider, and either one
/// can be taken.
fn divider_at(app: &App, panels: &Panels, row: u16, column: u16) -> Option<Divider> {
    let charts = panels.charts;
    if row + 1 == charts.y || row == charts.y {
        return Some(Divider::Top);
    }
    if row < charts.y {
        let list_end = panels.vms.right();
        if row >= panels.vms.y && column + 1 >= list_end && column <= panels.devices.x {
            return Some(Divider::Columns);
        }
        let events = panels.events;
        let on_events = events.height > 0 && column > events.x;
        let at_foot = row + 1 == events.bottom() || row == events.bottom();
        return (on_events && at_foot).then_some(Divider::Events);
    }
    if !in_area(charts, row, column) {
        return None;
    }
    let areas = chart_areas(charts, panels.tall, &app.sizes);
    if let Some(second) = areas.get(1)
        && (row + 1 == second[0].y || row == second[0].y)
    {
        return Some(Divider::ChartRows);
    }
    let right = areas[0][1].x;
    (column + 1 == right || column == right).then_some(Divider::ChartColumns)
}

/// The charts of the selected domain: CPU, memory, disk I/O and network.
fn draw_charts(frame: &mut Frame, app: &App, config: &Config, rows: &[[Rect; 2]]) {
    let top = rows[0];

    let entry = app.selected_entry();
    let name = entry
        .map(|entry| entry.domain.name.clone())
        .unwrap_or_default();
    let history = match entry {
        Some(entry) => app.history_for(entry.host),
        None => app.history_for(""),
    };
    let x_max = (history.len().max(2) - 1) as f64;

    let cpu = series(app, history, Metric::CpuPercent);
    let cpu_dataset = Dataset::default()
        .name("cpu")
        .data(&cpu)
        .marker(Marker::Braille)
        .graph_type(GraphType::Line)
        .style(config.colors.color("name"));
    draw_chart(
        frame,
        config,
        top[0],
        ChartSpec {
            title: format!("cpu % of {name}"),
            datasets: vec![cpu_dataset],
            y_bounds: [0.0, 100.0],
            y_title: "cpu %",
            y_labels: vec!["0".to_string(), "50".to_string(), "100".to_string()],
            x_max,
        },
    );

    let memory = in_gib(series(app, history, Metric::MemoryUsed));
    let memory_dataset = Dataset::default()
        .name("memory")
        .data(&memory)
        .marker(Marker::Braille)
        .graph_type(GraphType::Line)
        .style(config.colors.color("header"));
    let memory_max = in_gib(series(app, history, Metric::MemoryMax))
        .iter()
        .map(|(_, value)| *value)
        .fold(0.0_f64, f64::max)
        .max(1.0);
    draw_chart(
        frame,
        config,
        top[1],
        ChartSpec {
            title: format!("memory of {name}"),
            datasets: vec![memory_dataset],
            y_bounds: [0.0, memory_max],
            y_title: "GiB",
            y_labels: vec![
                "0".to_string(),
                format!("{:.1}", memory_max / 2.0),
                format!("{memory_max:.1}"),
            ],
            x_max,
        },
    );

    if rows.len() < 2 {
        return;
    }
    let bottom = rows[1];
    let read = in_megabytes(series(app, history, Metric::DiskRead));
    let write = in_megabytes(series(app, history, Metric::DiskWrite));
    let peak = peak_of([&read, &write]);
    let datasets = vec![
        dataset("read", &read, config.colors.color("host")),
        dataset("write", &write, config.colors.color("warning")),
    ];
    draw_chart(
        frame,
        config,
        bottom[0],
        ChartSpec {
            title: format!("disk i/o of {name}"),
            datasets,
            y_bounds: [0.0, peak],
            y_title: "MB/s",
            y_labels: vec![
                "0".to_string(),
                format!("{:.1}", peak / 2.0),
                format!("{peak:.1}"),
            ],
            x_max,
        },
    );

    let rx = in_megabytes(series(app, history, Metric::NetRx));
    let tx = in_megabytes(series(app, history, Metric::NetTx));
    let peak = peak_of([&rx, &tx]);
    let datasets = vec![
        dataset("rx", &rx, config.colors.color("value")),
        dataset("tx", &tx, config.colors.color("header")),
    ];
    draw_chart(
        frame,
        config,
        bottom[1],
        ChartSpec {
            title: format!("network of {name}"),
            datasets,
            y_bounds: [0.0, peak],
            y_title: "MB/s",
            y_labels: vec![
                "0".to_string(),
                format!("{:.1}", peak / 2.0),
                format!("{peak:.1}"),
            ],
            x_max,
        },
    );
}

/// The top of the y axis for a chart: the highest value of its series, and
/// never zero, since a chart scales itself to nothing then.
fn peak_of<const N: usize>(series: [&Vec<(f64, f64)>; N]) -> f64 {
    series
        .iter()
        .flat_map(|series| series.iter().map(|(_, value)| *value))
        .fold(0.0_f64, f64::max)
        .max(1.0)
}

/// One dataset for a chart.
fn dataset<'a>(name: &'a str, points: &'a [(f64, f64)], color: Color) -> Dataset<'a> {
    Dataset::default()
        .name(name)
        .data(points)
        .marker(Marker::Braille)
        .graph_type(GraphType::Line)
        .style(color)
}

/// The series of one metric for the selected domain.
fn series(app: &App, history: &History, metric: Metric) -> Vec<(f64, f64)> {
    match app.selected_domain() {
        Some(domain) => history.series(&domain.uuid, metric),
        None => Vec::new(),
    }
}

/// A series in gibibytes.
fn in_gib(series: Vec<(f64, f64)>) -> Vec<(f64, f64)> {
    series
        .into_iter()
        .map(|(x, value)| (x, value / 1024.0 / 1024.0 / 1024.0))
        .collect()
}

/// A series in megabytes per second.
fn in_megabytes(series: Vec<(f64, f64)>) -> Vec<(f64, f64)> {
    series
        .into_iter()
        .map(|(x, value)| (x, value / 1_000_000.0))
        .collect()
}

/// What one chart shows.
struct ChartSpec<'a> {
    /// The title of the panel.
    title: String,
    /// The series to draw.
    datasets: Vec<Dataset<'a>>,
    /// The lowest and highest value of the y axis.
    y_bounds: [f64; 2],
    /// The title of the y axis.
    y_title: &'a str,
    /// The labels of the y axis.
    y_labels: Vec<String>,
    /// The last position on the x axis.
    x_max: f64,
}

/// Draw a chart with its axes.
fn draw_chart(frame: &mut Frame, config: &Config, area: Rect, spec: ChartSpec<'_>) {
    let dim = Style::default().fg(config.colors.color("dim"));
    let title_style = Style::default().fg(config.colors.color("header"));
    let labels: Vec<Line> = spec
        .y_labels
        .into_iter()
        .map(|label| Line::from(Span::styled(label, title_style)))
        .collect();
    // The charts have no legend box: a chart of one series says what it shows
    // in its title already, and the box takes the room the plot needs.
    let chart = Chart::new(spec.datasets)
        .hidden_legend_constraints((Constraint::Length(0), Constraint::Length(0)))
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(dim)
                .title(Span::styled(format!(" {} ", spec.title), title_style)),
        )
        .x_axis(Axis::default().bounds([0.0, spec.x_max]).style(dim))
        .y_axis(
            Axis::default()
                .bounds(spec.y_bounds)
                .title(spec.y_title)
                .labels(labels)
                .style(dim),
        );

    frame.render_widget(chart, area);
}

/// The top line: what is connected, and how busy the host is.
fn draw_header(frame: &mut Frame, app: &App, config: &Config, area: Rect) {
    let style = Style::default().fg(config.colors.color("header"));

    let mut left = String::from("libvirt-top");
    if !app.read_write {
        left.push_str("  read-only");
    }
    // The header tells about the host of the VM that is selected. The URI
    // is as long as it is, so the short form of it is what fits here.
    let sample = app.selected_sample().or_else(|| app.samples.first());
    if let Some(sample) = sample {
        left.push_str(&format!("  {}", uri::short(&sample.host.uri)));
        left.push_str(&format!("  {} CPUs", sample.host.cpus));
        if let Some(overcommit) = sample.host.vcpu_overcommit {
            left.push_str(&format!("  {overcommit:.1}x vCPU"));
        }
        left.push_str(&format!("  {}", format::bytes(sample.host.memory_bytes)));
        if let Some(overcommit) = sample.host.memory_overcommit {
            left.push_str(&format!("  {overcommit:.1}x memory"));
        }
        if let Some(percent) = sample.host.cpu_percent {
            left.push_str(&format!("  host cpu {percent:.0}%"));
        }
        if let Some(available) = sample.host.available_bytes {
            left.push_str(&format!("  {} free", format::bytes(available)));
        }
        if let Some(ksm) = sample.host.ksm_shared_bytes {
            left.push_str(&format!("  ksm {}", format::bytes(ksm)));
        }
        if let (Some(total), Some(free)) = (sample.host.hugepages_total, sample.host.hugepages_free)
        {
            left.push_str(&format!("  huge {free}/{total}"));
        }
    }
    if let Some(sort) = app.sort {
        let arrow = match sort.direction {
            SortDirection::Ascending => "^",
            SortDirection::Descending => "v",
        };
        left.push_str(&format!("  sort {} {arrow}", sort.key.heading()));
    }

    // The keys take the room the host leaves. The help key is always there,
    // since it shows the others.
    let keymap = &config.keymap;
    let mut hints = vec![
        "enter commands".to_string(),
        format!("{} connect", key_name(&keymap.connect)),
        format!("{} inspect", key_name(&keymap.inspect)),
        format!("{} filter", key_name(&keymap.filter)),
        "1-7 sort".to_string(),
        format!("{} help", key_name(&keymap.help)),
    ];
    let room = (area.width as usize).saturating_sub(left.chars().count() + 4);
    while hints.len() > 1 && hints.join("  ").chars().count() > room {
        hints.remove(hints.len() - 2);
    }
    let keys = hints.join("  ");
    let keys_width = (keys.chars().count() as u16 + 2).max(8);
    let columns =
        Layout::horizontal([Constraint::Min(0), Constraint::Length(keys_width)]).split(area);

    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(left, style))),
        columns[0],
    );
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            keys,
            Style::default().fg(config.colors.color("header")),
        ))),
        columns[1],
    );
}

/// The width of the name and its mark in the NAME column.
const NAME_WIDTH: usize = 9;

/// The width of the icon of the operating system and the space after it.
const ICON_WIDTH: usize = 2;

/// The most of a connection URI the HOST column shows.
const HOST_WIDTH: usize = 24;

/// The blank column `Table` puts between two columns of the VM list.
const COLUMN_SPACING: u16 = 1;

/// The rows of the devices table that are not a part of the VM: its border,
/// the headings and the blank line under them.
const TABLE_FRAME_ROWS: u16 = TABLE_HEADING_ROWS + 2;

/// The rows under the headings of a table that are not a row of it: the
/// blank line that sets the headings off from the rest.
const TABLE_HEADING_ROWS: u16 = 1;

/// The rows the charts keep when the screen is short: the border and one
/// line of a plot.
const CHART_FLOOR: u16 = 3;

/// The narrowest column the reason of an event wraps in: below it the reason
/// goes under the event, where it has the width of the panel.
const DETAIL_ROOM: usize = 24;

/// The width of the age at the right of an event.
const AGE_WIDTH: usize = 8;

/// The most rows between the header and the bottom line that a screen has with
/// a single row of charts.
const TALL_ROWS: u16 = 22;

/// The width of the column the events and the devices table
/// share.
const RIGHT_WIDTH: u16 = 64;

/// The narrowest the right column is drawn: below it the address and the
/// rates of an interface can no longer be told apart, and the list is cut
/// rather than the column.
const MIN_READINGS_WIDTH: u16 = 48;

/// The narrowest the user can make the VM list or the column beside it.
const MIN_COLUMN_WIDTH: u16 = 20;

/// The width of a MAC address.
const MAC_WIDTH: u16 = 17;

/// The widths of the columns of the VM list, in order.
const WIDTHS: [u16; 8] = [
    // HOST
    14,
    // NAME
    (ICON_WIDTH + NAME_WIDTH) as u16,
    // STATE
    7,
    // VCPUS
    5,
    // CPU%
    6,
    // MEM
    13,
    // DISK R/W
    13,
    // NET R/T
    11,
];

/// The place of the MEM column in the VM list.
const MEMORY_COLUMN: usize = 5;

/// The widths the columns of the VM list give way to on a narrow screen, one
/// step after the other.
const NARROWER: [[u16; 8]; 5] = [
    // No usual text is cut.
    [14, (ICON_WIDTH + NAME_WIDTH) as u16, 7, 4, 6, 12, 12, 11],
    // The URI, the name, the state and the memory are whole.
    [14, (ICON_WIDTH + NAME_WIDTH) as u16, 7, 3, 5, 11, 11, 11],
    // The rest still tells the VMs apart.
    [9, 8, 4, 3, 4, 11, 8, 8],
    [6, 6, 2, 1, 2, 11, 6, 6],
    [0; 8],
];

/// The cells of the VM list that no column has: the border, the mark of the
/// selection and the blank columns.
const LIST_FRAME: u16 = 2 + 2 + COLUMN_SPACING * 7;

/// The narrowest a table can be and still show its columns whole: the sum of
/// what every column keeps and the cells around them.
fn table_needs(minimums: [u16; 8]) -> u16 {
    minimums.iter().sum::<u16>() + LIST_FRAME
}

/// The widths `minimums` come to when a table narrower than they need spreads
/// a shortage of `short` cells over them: one cell off every column in turn
/// until the shortage is gone. The cells no text needs go first.
fn shortage(mut minimums: [u16; 8], short: usize) -> [u16; 8] {
    let mut left = short;
    for floors in NARROWER {
        // A list too narrow for even its borders has no more cells to give.
        while left > 0
            && minimums
                .iter()
                .zip(floors)
                .any(|(width, floor)| *width > floor)
        {
            for (width, floor) in minimums.iter_mut().zip(floors) {
                if left > 0 && *width > floor {
                    *width -= 1;
                    left -= 1;
                }
            }
        }
    }
    minimums
}

/// The width of a cell of the VM list, in cells: its longest line.
fn cell_width(text: &Text) -> u16 {
    text.iter().map(Line::width).max().unwrap_or(0) as u16
}

/// The least the columns of the VM list take, with `fixed` for the first five.
///
/// They keep at least the width of their heading, and the name and the state
/// keep their whole text. The memory and the rates keep their headings too.
fn list_minimums([host, name, state, vcpus, cpu]: [u16; 5]) -> [u16; 8] {
    let [_, _, _, _, _, memory, disk, net] = WIDTHS;
    [host, name, state, vcpus, cpu, memory, disk, net]
}

/// The widths of the columns of the VM list, as the table lays them out.
///
/// The host, the name, the state and the counts are as wide as their text, and
/// the memory and the rates as their least; every column takes an even share
/// of the room that is left, so a wide screen spaces them alike and does not
/// leave empty cells after the last column.
fn list_widths(width: u16, fixed: [u16; 5]) -> [u16; 8] {
    let minimums = list_minimums(fixed);
    let needed = table_needs(minimums);
    match width.checked_sub(needed) {
        // Every column takes an even share of the room left, so the columns
        // are spaced alike and a wide screen has no empty cells after the
        // last column. The cells the share leaves go to the last columns.
        Some(spare) => {
            let share = spare / 8;
            let left = spare % 8;
            std::array::from_fn(|index| {
                minimums[index] + share + u16::from(index as u16 >= 8 - left)
            })
        }
        None => shortage(minimums, usize::from(needed - width)),
    }
}

/// The mark after the name of a VM whose guest agent is connected.
const AGENT_MARK: &str = " ✓";

/// The mark after the name of a container.
pub const CONTAINER_MARK: &str = " ct";

/// The VM list.
fn draw_vms(
    frame: &mut Frame,
    app: &mut App,
    config: &Config,
    area: Rect,
    laid_out: [u16; 5],
) -> [u16; 5] {
    // The border, the column headings and the blank line under them take four
    // rows away, and the memory breakdown of the selected VM one.
    app.visible_rows = area.height.saturating_sub(4 + TABLE_HEADING_ROWS) as usize;
    let header_style = Style::default()
        .fg(config.colors.color("header"))
        .add_modifier(Modifier::BOLD);

    // There is no SWAP column: the guest's swap is only known when the agent
    // read its /proc/meminfo, which is off by default, and a column of dashes
    // says less than the room it takes. The devices panel and the details
    // popup show the swap when it is known.
    let heading_text = [
        "HOST", "NAME", "STATE", "VCPUS", "CPU%", "MEM", "DISK R/W", "NET R/T",
    ];
    let headings = heading_text.map(Cell::from);

    // The list is as tall as the VMs it was given room for, so a VM more than
    // that goes below the border, which is drawn after the rows.
    let offset = app.vm_offset();
    let rows: Vec<_> = app
        .visible_domains()
        .into_iter()
        .enumerate()
        .skip(offset)
        .map(|(index, entry)| vm_cells(entry.host, entry.domain, index == app.selected, config))
        .collect();
    // The host, the name, the state and the counts are as wide as their
    // headings and their text, and the memory and the rates take the room
    // that leaves. The columns are measured from what the rows draw, so the
    // panel is no wider than it has to be. The rows are measured on their
    // own, since the box the list was given was laid out for the width of
    // the last frame.
    let shown = rows.iter().take(app.visible_rows);
    let fixed: [u16; 5] = std::array::from_fn(|column| {
        shown
            .clone()
            .map(|row| cell_width(&row.cells[column].content))
            .chain(std::iter::once(heading_text[column].chars().count() as u16))
            .max()
            .unwrap_or(WIDTHS[column])
    });
    let visible_rows = app.visible_rows;
    // The rows are the ones from the app's offset, so the selection is
    // counted from there too.
    let selected = app.selected.saturating_sub(offset);
    let table_rows = rows
        .iter()
        .take(visible_rows)
        .enumerate()
        .map(|(index, row)| {
            let cells = row
                .cells
                .iter()
                .map(|cell| Cell::from(cell.content.clone()).style(cell.style));
            Row::new(cells).height(if index == selected { 2 } else { 1 })
        });
    // The columns are the ones the list was laid out by, so the table draws
    // them over exactly the room the panel was given.
    let columns = list_widths(area.width, laid_out);
    let widths = columns.map(Constraint::Length);
    let table = Table::new(table_rows, widths)
        .header(
            Row::new(headings)
                .style(header_style)
                .bottom_margin(TABLE_HEADING_ROWS),
        )
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(panel_border(app, Panel::Vms, config))
                .title(format!(" {} ", Panel::Vms.title())),
        )
        .row_highlight_style(
            Style::default()
                .fg(Color::Black)
                .bg(config.colors.color("highlight")),
        )
        .highlight_symbol("> ");

    // The cells keep the colours they have elsewhere. The table draws the
    // highlight before the cells, so the text of the selected row would
    // vanish into it: the cells are drawn again over the highlight instead.
    let highlight = Style::default()
        .fg(Color::Black)
        .bg(config.colors.color("highlight"));
    let mut state = TableState::default().with_selected(Some(selected));
    frame.render_stateful_widget(table, area, &mut state);

    // The table keeps the offset of the selection in its state, which it
    // sets from how many rows fit; the row is placed with the offset the
    // app uses when it scrolls the list, so the two agree.
    let rows_on_screen = app.visible_rows.max(1);
    let offset = selected.saturating_sub(rows_on_screen.saturating_sub(1));
    let selected_row = state
        .selected()
        .and_then(|selected| rows.get(selected).cloned());
    if let Some(selected) = state.selected() {
        // The block takes the border, the headings the first line below it
        // and the blank line under them, and the selection symbol the two
        // columns on the left. The row is
        // placed with the same offset the table scrolls with.
        let inner = Block::default().borders(Borders::ALL).inner(area);
        let row_area = Rect {
            x: inner.x + 2,
            y: inner.y + 2 + selected.saturating_sub(offset) as u16,
            width: inner.width.saturating_sub(2),
            height: 2,
        }
        .intersection(inner);
        // The text of the row is drawn on a buffer of its own, in black on
        // the highlight, and copied over the one the table drew.
        let mut text = Buffer::empty(row_area);
        text.set_style(row_area, highlight);
        if let Some(row) = selected_row {
            // The table lays the columns out over the room inside its
            // border, which is not always the width the headings ask for: it
            // spreads spare cells out, and squeezes them out of the last
            // columns. The row drawn here goes in the same columns.
            let columns = Layout::horizontal(widths)
                .flex(Flex::Legacy)
                .spacing(COLUMN_SPACING)
                .split(Rect {
                    x: row_area.x,
                    width: row_area.width,
                    height: 1,
                    ..row_area
                });
            for (index, (cell, column)) in row.cells.iter().zip(columns.iter()).enumerate() {
                // The text starts at the left of its column, and is cut off
                // at the right, the way the table draws the other rows.
                let area = Rect {
                    x: column.x,
                    width: column.width,
                    ..row_area
                };
                text.set_style(area, highlight);
                // The rates have no second line, so the memory breakdown runs
                // on under them and does not widen its column.
                let area = if index == MEMORY_COLUMN {
                    Rect {
                        width: row_area.right().saturating_sub(column.x),
                        ..area
                    }
                } else {
                    area
                };
                ratatui::widgets::Widget::render(plain(&cell.content), area, &mut text);
            }
        }
        // Every cell of the row goes over the highlight, with the style the
        // table drew: `set_style` takes a patch in which an unset colour
        // leaves the cell as it is, so the row is copied cell by cell.
        let buffer = frame.buffer_mut();
        for y in row_area.y..row_area.bottom() {
            for x in row_area.x..row_area.right() {
                let drawn = text[(x, y)].clone();
                let target = match buffer.cell_mut((x, y)) {
                    Some(target) => target,
                    None => continue,
                };
                let symbol = drawn.symbol().to_string();
                target.set_symbol(&symbol);
                target.set_fg(drawn.fg);
                target.set_bg(drawn.bg);
                target.modifier = drawn.modifier;
            }
        }
    }
    fixed
}

/// The same text with the colours taken out of it.
///
/// The selected row says what it says with black on the highlight, so the
/// colours the text has everywhere else are not wanted on it.
fn plain(text: &Text) -> Text<'static> {
    let lines = text
        .lines
        .iter()
        .map(|line| {
            Line::from(
                line.spans
                    .iter()
                    .map(|span| Span::raw(span.content.to_string()))
                    .collect::<Vec<_>>(),
            )
        })
        .collect::<Vec<_>>();
    Text::from(lines)
}

/// One cell of a row of the VM list: its text and its style.
#[derive(Clone)]
struct RowCell<'a> {
    /// What the cell shows.
    content: Text<'a>,
    /// How it is drawn, unless it is on the selected row.
    style: Style,
}

/// The cells of one row of the VM list, in the order of its columns.
#[derive(Clone)]
struct RowCells<'a> {
    /// The cells themselves.
    cells: [RowCell<'a>; 8],
}

/// The cells of one row of the VM list.
///
/// The selected row has the memory breakdown on a second line.
fn vm_cells<'a>(
    host: &'a str,
    domain: &'a Domain,
    selected: bool,
    config: &'a Config,
) -> RowCells<'a> {
    let text = |value: String, style: Style| RowCell {
        content: Text::from(value),
        style,
    };
    RowCells {
        cells: [
            text(
                host.chars().take(HOST_WIDTH).collect(),
                text_style("host", config),
            ),
            name_cell(domain, config),
            text(
                fit(domain.state.as_str(), WIDTHS[2] as usize),
                state_style(domain.state, config),
            ),
            text(
                fit(&domain.vcpus.to_string(), WIDTHS[3] as usize),
                text_style("value", config),
            ),
            text(
                fit(&format::percent(domain.cpu.percent), WIDTHS[4] as usize),
                cpu_style(domain, config),
            ),
            memory_cell(&domain.memory, selected, config),
            rate_cell(
                domain.disk.read_per_s,
                domain.disk.write_per_s,
                "host",
                "warning",
                config,
            ),
            rate_cell(
                domain.net.rx_per_s,
                domain.net.tx_per_s,
                "value",
                "header",
                config,
            ),
        ],
    }
}

/// The icon of an operating system, from the Nerd Fonts.
fn os_icon(os: OsFamily) -> &'static str {
    match os {
        OsFamily::Linux => "\u{f17c}",
        OsFamily::Macos => "\u{f179}",
        OsFamily::Windows => "\u{f17a}",
    }
}

/// The icon of a container, from the Nerd Fonts.
const CONTAINER_ICON: &str = "\u{f4b7}";

/// The NAME cell: the icon of the operating system, the name, and a check mark
/// when the guest agent is connected. A container has an icon of its own, and
/// a tag after its name when the icons are off.
fn name_cell(domain: &Domain, config: &Config) -> RowCell<'static> {
    let container = domain.kind == DomainKind::Container;
    let (mark, colour) = if container && !config.os_icons {
        (CONTAINER_MARK, "dim")
    } else if domain.state == DomainState::Running && domain.agent_connected == Some(true) {
        (AGENT_MARK, "running")
    } else {
        ("", "running")
    };
    let width = NAME_WIDTH.saturating_sub(mark.chars().count());
    let mut spans = Vec::new();
    if config.os_icons {
        // The names line up, so a domain without an icon keeps its room.
        let icon = if container {
            CONTAINER_ICON
        } else {
            domain.os.map_or("", os_icon)
        };
        spans.push(Span::styled(
            fit(icon, ICON_WIDTH),
            text_style("label", config),
        ));
    }
    spans.push(Span::styled(
        fit(&domain.name, width),
        text_style("name", config),
    ));
    spans.push(Span::styled(
        mark,
        Style::default().fg(config.colors.color(colour)),
    ));
    RowCell {
        content: Text::from(Line::from(spans)),
        style: Style::default(),
    }
}

/// The MEM cell: used against the maximum, and with `breakdown` a second line
/// with free, cache and available.
fn memory_cell(memory: &Memory, breakdown: bool, config: &Config) -> RowCell<'static> {
    let sizes = Line::from(format::pair_short(memory.used_bytes, memory.max_bytes));
    if !breakdown {
        return RowCell {
            content: Text::from(sizes),
            style: Style::default(),
        };
    }
    let label = Style::default().fg(config.colors.color("label"));
    let value = Style::default().fg(config.colors.color("value"));
    let mut breakdown = Vec::new();
    for (index, (prefix, bytes)) in [
        ("f", memory.free_bytes),
        ("c", memory.cache_bytes),
        ("a", memory.available_bytes),
    ]
    .into_iter()
    .enumerate()
    {
        if index > 0 {
            breakdown.push(Span::raw(" "));
        }
        breakdown.push(Span::styled(prefix, label));
        breakdown.push(Span::styled(format::bytes_tight_or_dash(bytes), value));
    }
    RowCell {
        content: Text::from(vec![sizes, Line::from(breakdown)]),
        style: Style::default(),
    }
}

/// The style of a text that has a colour of its own.
///
/// The names are those of the colours in the configuration file.
fn text_style(name: &str, config: &Config) -> Style {
    Style::default().fg(config.colors.color(name))
}

/// The CPU cell, in yellow once the domain keeps its vCPUs busy.
fn cpu_style(domain: &Domain, config: &Config) -> Style {
    match domain.cpu.percent {
        Some(percent) if percent >= 75.0 => text_style("paused", config),
        _ => Style::default(),
    }
}

/// A cell with two rates in it, the first one in the colour of `first` and
/// the second in the colour of `second`.
fn rate_cell(
    first: Option<f64>,
    second: Option<f64>,
    first_colour: &str,
    second_colour: &str,
    config: &Config,
) -> RowCell<'static> {
    RowCell {
        content: Text::from(Line::from(vec![
            Span::styled(
                format::rate_compact(first),
                text_style(first_colour, config),
            ),
            Span::styled("/", Style::default().fg(config.colors.color("dim"))),
            Span::styled(
                format::rate_compact(second),
                text_style(second_colour, config),
            ),
        ])),
        style: Style::default(),
    }
}

/// The colour of a domain state.
fn state_style(state: DomainState, config: &Config) -> Style {
    let name = match state {
        DomainState::Running => "running",
        DomainState::Paused => "paused",
        _ => "stopped",
    };
    Style::default().fg(config.colors.color(name))
}

/// The style of the border of a panel.
///
/// The panel the keyboard acts on has a border of its own, so it is clear
/// where the keys go.
fn panel_border(app: &App, panel: Panel, config: &Config) -> Style {
    if app.panel == panel {
        Style::default()
            .fg(config.colors.color("focus"))
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(config.colors.color("dim"))
    }
}

/// The popup with the commands of the selected domain.
fn draw_commands(frame: &mut Frame, app: &App, config: &Config, area: Rect) -> Rect {
    let dim = Style::default().fg(config.colors.color("dim"));
    let header = Style::default().fg(config.colors.color("header"));
    let mut lines = vec![
        Line::from(Span::styled(
            app.selected_name().unwrap_or_default(),
            header.add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
    ];
    for (index, command) in app.commands().iter().enumerate() {
        let selected = index == app.selected_command;
        let marker = if selected { ">" } else { " " };
        let mut style = if command.disabled.is_some() {
            dim
        } else {
            header
        };
        if selected {
            style = style.add_modifier(Modifier::BOLD);
        }
        // The commands with a key of their own show it.
        let key = match command.run {
            Run::Connect => key_name(&config.keymap.connect),
            Run::Inspect => key_name(&config.keymap.inspect),
            Run::Action(_) => "",
        };
        lines.push(Line::from(Span::styled(
            format!("{marker} {:<24}{key}", command.label),
            style,
        )));
    }
    lines.push(Line::from(""));
    lines.push(Line::from("enter  run"));
    lines.push(Line::from("esc    close"));

    // The title says once why the commands of a read-only connection are dim.
    let title = if app.read_write {
        " commands "
    } else {
        " commands (read-only, needs --rw) "
    };
    let width = area.width.saturating_sub(8).min(50);
    let height = area.height.saturating_sub(2).min(lines.len() as u16 + 2);
    let popup_area = Rect {
        x: area.x + (area.width.saturating_sub(width)) / 2,
        y: area.y + (area.height.saturating_sub(height)) / 2,
        width,
        height,
    };

    frame.render_widget(Clear, popup_area);
    frame.render_widget(
        Paragraph::new(lines).block(
            Block::default()
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .title(title)
                .title_alignment(Alignment::Center),
        ),
        popup_area,
    );
    popup_area
}

/// Cut text down to a column.
///
/// The cut text is padded to its width too: the column of a row is the whole
/// width the row gives it, so a name that shares a word with the next column
/// does not run into it.
fn fit(text: &str, width: usize) -> String {
    let text: String = text.chars().take(width).collect();
    let used = text.chars().count();
    format!("{text}{}", " ".repeat(width.saturating_sub(used)))
}

/// `text` in lines of at most `room` cells, broken at its spaces, or where the
/// room ends in a word that is wider than the room.
fn wrapped_words(text: &str, room: usize) -> Vec<String> {
    let room = room.max(1);
    let mut lines = Vec::new();
    let mut line = String::new();
    let mut used = 0;
    for word in text.split_whitespace() {
        let length = word.chars().count();
        if used > 0 && used + 1 + length <= room {
            line.push(' ');
            used += 1;
        } else if used > 0 {
            lines.push(std::mem::take(&mut line));
            used = 0;
        }
        for c in word.chars() {
            if used == room {
                lines.push(std::mem::take(&mut line));
                used = 0;
            }
            line.push(c);
            used += 1;
        }
    }
    lines.push(line);
    lines
}

/// The widths of the host, the domain and the kind of the events: those of
/// their longest text, so nothing of them is cut.
fn event_columns(events: &[&events::Event]) -> [usize; 3] {
    let widest = |text: fn(&events::Event) -> String| {
        events
            .iter()
            .map(|event| text(event).chars().count())
            .max()
            .unwrap_or(0)
    };
    [
        widest(|event| uri::short(&event.host)),
        widest(|event| event.domain.clone()),
        widest(|event| event.kind.clone()),
    ]
}

/// The lines of one event in a panel of `width`: the host, the domain, the
/// kind and the reason, with the age at the right of the first line.
///
/// The reason wraps in a column of its own. On a panel too narrow for that it
/// goes under the event, indented, where it has the width of the panel, unless
/// the event is short enough for one line.
fn event_lines(
    event: &events::Event,
    [host, domain, kind]: [usize; 3],
    width: u16,
    now: u64,
) -> Vec<String> {
    let inner = width.saturating_sub(2) as usize;
    let room = inner.saturating_sub(AGE_WIDTH);
    let detail = event.detail.as_deref().unwrap_or("-");
    let name = uri::short(&event.host);
    let before = host + domain + kind + 3;
    let age = format::ago(event.at_ms, now);

    // A reason shorter than that needs only its own width.
    let mut lines = if before + detail.chars().count().min(DETAIL_ROOM) <= room {
        let head = format!(
            "{name:<host$} {:<domain$} {:<kind$} ",
            event.domain, event.kind
        );
        wrapped_words(detail, room - before)
            .into_iter()
            .enumerate()
            .map(|(index, line)| {
                let left = if index == 0 { head.as_str() } else { "" };
                format!("{left:<before$}{line}")
            })
            .collect()
    } else {
        let head = format!("{name} {} {}", event.domain, event.kind);
        let whole = format!("{head} {detail}");
        if whole.chars().count() <= room {
            return vec![format!("{whole:<room$}{age:>AGE_WIDTH$}")];
        }
        let mut lines = wrapped_words(&head, room);
        if event.detail.is_some() {
            let reason = wrapped_words(detail, inner.saturating_sub(2));
            lines.extend(reason.into_iter().map(|line| format!("  {line}")));
        }
        lines
    };
    lines[0] = format!("{:<room$}{age:>AGE_WIDTH$}", lines[0]);
    lines
}

/// The rows the events need in a panel of `width`, without its border, and
/// none while the panel is not drawn.
fn events_rows(app: &App, width: u16) -> u16 {
    if app.events_lines() == 0 {
        return 0;
    }
    let events = app.visible_events();
    let columns = event_columns(&events);
    let rows: usize = events
        .iter()
        .map(|event| event_lines(event, columns, width, event.at_ms).len())
        .sum();
    // An empty panel says that no event matches.
    rows.clamp(1, u16::MAX as usize) as u16
}

/// The events panel.
fn draw_events(frame: &mut Frame, app: &App, config: &Config, area: Rect) {
    let now = events::now_ms();
    let events = app.visible_events();
    let columns = event_columns(&events);
    let mut lines: Vec<Line> = events
        .iter()
        .flat_map(|event| {
            // The problems libvirt-top logs itself stand out from libvirt's
            // events, and so do the events of the VM that is selected.
            let selected = app
                .selected_entry()
                .is_some_and(|entry| entry.domain.name == event.domain);
            let style = if event.is_error() {
                Style::default().fg(config.colors.color("warning"))
            } else if selected {
                Style::default().fg(config.colors.color("header"))
            } else {
                Style::default()
            };
            event_lines(event, columns, area.width, now)
                .into_iter()
                .map(move |text| Line::from(Span::styled(text, style)))
        })
        .collect();
    if lines.is_empty() {
        lines.push(Line::from("no events yet"));
    }

    let title = if app.event_search.is_empty() {
        " events ".to_string()
    } else {
        format!(" events matching {} ", app.event_search)
    };

    frame.render_widget(
        Paragraph::new(lines)
            .style(Style::default().fg(config.colors.color("dim")))
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .border_type(BorderType::Rounded)
                    .border_style(panel_border(app, Panel::Events, config))
                    .title(title),
            ),
        area,
    );
}

/// The bottom line: the filter or search bar, while one is open.
///
/// The line is always there, so the panels below it do not move when a bar
/// opens.
fn draw_bottom(frame: &mut Frame, app: &App, config: &Config, area: Rect) {
    let style = Style::default().fg(config.colors.color("dim"));
    let line = match (&app.filter_input, &app.event_search_input) {
        (Some(input), _) => Line::from(vec![
            Span::styled("filter: ", style),
            Span::styled(
                input.clone(),
                Style::default().fg(config.colors.color("header")),
            ),
        ]),
        (_, Some(input)) => Line::from(vec![
            Span::styled("search: ", style),
            Span::styled(
                input.clone(),
                Style::default().fg(config.colors.color("header")),
            ),
        ]),
        (None, None) => Line::from(""),
    };

    frame.render_widget(Paragraph::new(line), area);
}

/// The help popup.
fn draw_help(frame: &mut Frame, config: &Config, area: Rect) -> Rect {
    let keymap = &config.keymap;
    let lines = vec![
        Line::from(Span::styled(
            "libvirt-top keys",
            Style::default()
                .fg(config.colors.color("header"))
                .add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
        key_line(
            &format!(
                "{} / {}",
                key_name(&keymap.next_panel),
                key_name(&keymap.previous_panel)
            ),
            "next / previous panel",
        ),
        key_line(
            &format!("{} {} up down", keymap.down, keymap.up),
            "scroll the list of the panel",
        ),
        key_line("1 - 7", "sort by column, or click its heading"),
        key_line(&keymap.clear_sort, "stop sorting"),
        key_line(&keymap.filter, "filter the VM list"),
        key_line("enter", "show the commands of the selected VM"),
        key_line(&keymap.inspect, "inspect the selected VM"),
        key_line(&keymap.connect, "connect to the selected VM"),
        key_line(&keymap.event_search, "search the events"),
        key_line(
            &format!("{} {}", keymap.shrink_events, keymap.grow_events),
            "resize the events panel",
        ),
        key_line(
            &format!("{} {}", keymap.narrow_list, keymap.widen_list),
            "resize the VM list, or drag its border",
        ),
        key_line(
            &format!("{} {}", keymap.shrink_top, keymap.grow_top),
            "move the charts, or drag their border",
        ),
        key_line(&keymap.reset_sizes, "reset the sizes of the panels"),
        key_line(&keymap.toggle_events, "hide the events panel"),
        key_line(&keymap.mouse, "toggle mouse capture"),
        key_line(&keymap.redraw, "force a redraw"),
        key_line(&keymap.quit, "quit"),
        Line::from(""),
        key_line(&keymap.confirm, "confirm a command"),
        key_line("esc", "close a popup"),
    ];

    // The popup is as tall as its text, with a border around it.
    let width = area.width.saturating_sub(8).min(60);
    let height = (area.height.saturating_sub(2)).min(lines.len() as u16 + 2);
    let popup_area = Rect {
        x: area.x + (area.width.saturating_sub(width)) / 2,
        y: area.y + (area.height.saturating_sub(height)) / 2,
        width,
        height,
    };

    frame.render_widget(Clear, popup_area);
    frame.render_widget(
        Paragraph::new(lines).wrap(Wrap { trim: true }).block(
            Block::default()
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .title(" help ")
                .title_alignment(Alignment::Center),
        ),
        popup_area,
    );
    popup_area
}

/// The narrowest the inspect popup is drawn, so a short text does not make it
/// a sliver.
const MIN_INSPECT_WIDTH: u16 = 40;

/// The popup that shows the XML of a domain.
fn draw_inspect(
    frame: &mut Frame,
    app: &App,
    config: &Config,
    domain: &str,
    xml: &str,
    area: Rect,
) -> Rect {
    let mut lines: Vec<Line> = vec![Line::from(Span::styled(
        format!(" {domain} "),
        Style::default()
            .fg(config.colors.color("header"))
            .add_modifier(Modifier::BOLD),
    ))];

    match &app.guest {
        Some(guest) if !guest.is_empty() => {
            let os = &guest.os;
            if !os.name.is_empty() {
                lines.push(Line::from(format!(
                    "  os    {} {} {}",
                    os.name, os.version, os.machine
                )));
            }
            if !os.hostname.is_empty() {
                lines.push(Line::from(format!("  host  {}", os.hostname)));
            }
            for address in &guest.addresses {
                lines.push(Line::from(format!(
                    "  ip    {}{} {}",
                    address.address,
                    address
                        .prefix
                        .map(|prefix| format!("/{prefix}"))
                        .unwrap_or_default(),
                    address.kind
                )));
            }
            for filesystem in &guest.filesystems {
                let style = if format::is_full(filesystem.used_bytes, filesystem.total_bytes) {
                    Style::default().fg(config.colors.color("paused"))
                } else {
                    Style::default().fg(config.colors.color("dim"))
                };
                lines.push(Line::from(Span::styled(
                    format!(
                        "  fs    {} {}/{} {}",
                        filesystem.mountpoint,
                        format::bytes_short(filesystem.used_bytes.unwrap_or(0)),
                        format::bytes_short(filesystem.total_bytes.unwrap_or(0)),
                        filesystem.kind
                    ),
                    style,
                )));
            }
            lines.push(Line::from(""));
        }
        _ => {
            let has_agent = app
                .selected_domain()
                .is_none_or(|domain| domain.kind == DomainKind::Vm);
            if app.read_write && has_agent && app.meminfo.is_none() {
                lines.push(Line::from("  the guest agent did not answer"));
                lines.push(Line::from(""));
            }
        }
    }

    if let Some(info) = &app.meminfo
        && !info.is_empty()
    {
        lines.push(Line::from(format!(
            "  mem    total {}  used {}  free {}  shared {}",
            format::bytes_short_or_dash(info.total_bytes),
            format::bytes_short_or_dash(info.used_bytes()),
            format::bytes_short_or_dash(info.free_bytes),
            format::bytes_short_or_dash(info.shared_bytes),
        )));
        lines.push(Line::from(format!(
            "  mem    cache {}  avail {}",
            format::bytes_short_or_dash(info.cache_bytes()),
            format::bytes_short_or_dash(info.available_bytes),
        )));
        if info.swap_total_bytes.is_some() || info.swap_free_bytes.is_some() {
            lines.push(Line::from(format!(
                "  swap   total {}  used {}  free {}",
                format::bytes_short_or_dash(info.swap_total_bytes),
                format::bytes_short_or_dash(info.swap_used_bytes()),
                format::bytes_short_or_dash(info.swap_free_bytes),
            )));
        }
        let blank = lines
            .last()
            .is_some_and(|line| line.spans.iter().all(|span| span.content.is_empty()));
        if !blank {
            lines.push(Line::from(""));
        }
    }

    // The popup is as large as its whole text, so it keeps its size while the
    // text scrolls, and stops at the edges of the screen.
    let longest = lines
        .iter()
        .map(Line::width)
        .chain(xml.lines().map(|line| line.chars().count()))
        .max()
        .unwrap_or(0);
    let width = (longest.min(area.width as usize) as u16 + 2)
        .max(MIN_INSPECT_WIDTH)
        .min(area.width.saturating_sub(4));
    let height = ((lines.len() + xml.lines().count()).min(area.height as usize) as u16 + 2)
        .min(area.height.saturating_sub(2));
    let popup_area = Rect {
        x: area.x + (area.width.saturating_sub(width)) / 2,
        y: area.y + (area.height.saturating_sub(height)) / 2,
        width,
        height,
    };

    for line in xml.lines().skip(app.inspect_scroll) {
        lines.push(Line::from(Span::styled(
            line.to_string(),
            Style::default().fg(config.colors.color("dim")),
        )));
    }

    frame.render_widget(Clear, popup_area);
    frame.render_widget(
        Paragraph::new(lines).block(
            Block::default()
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .title(" inspect ")
                .title_alignment(Alignment::Center),
        ),
        popup_area,
    );
    popup_area
}

/// The line of the confirm popup that runs the action. The next one cancels.
const CONFIRM_LINE: usize = 2;

/// The popup that asks before an action runs.
fn draw_confirm(
    frame: &mut Frame,
    config: &Config,
    action: &Action,
    domain: &str,
    area: Rect,
) -> Rect {
    let width = area.width.saturating_sub(8).min(70);
    let height = 8;
    let popup_area = Rect {
        x: area.x + (area.width.saturating_sub(width)) / 2,
        y: area.y + (area.height.saturating_sub(height)) / 2,
        width,
        height,
    };

    let lines = vec![
        Line::from(Span::styled(
            action.question(domain),
            Style::default()
                .fg(config.colors.color("header"))
                .add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
        Line::from(format!("{:<6} run it", key_name(&config.keymap.confirm))),
        Line::from("esc    cancel"),
    ];

    frame.render_widget(Clear, popup_area);
    frame.render_widget(
        Paragraph::new(lines).block(
            Block::default()
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .title(" confirm ")
                .title_alignment(Alignment::Center),
        ),
        popup_area,
    );
    popup_area
}

/// The line of the commands and the connect popup with the first thing to
/// pick. The last line cancels.
const PICKS_LINE: usize = 2;

/// The popup that asks how to connect to a domain.
fn draw_connect(
    frame: &mut Frame,
    config: &Config,
    domain: &str,
    targets: &[Target],
    selected: usize,
    area: Rect,
) -> Rect {
    let header = Style::default().fg(config.colors.color("header"));
    let mut lines = vec![
        Line::from(Span::styled(
            format!("Connect to {domain}"),
            header.add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
    ];
    for (index, target) in targets.iter().enumerate() {
        let (marker, style) = if index == selected {
            (">", header.add_modifier(Modifier::BOLD))
        } else {
            (" ", Style::default())
        };
        lines.push(Line::from(Span::styled(
            format!("{marker} {}", target.label()),
            style,
        )));
    }
    lines.push(Line::from(""));
    if targets.contains(&Target::Console) {
        lines.push(Line::from("ctrl+] leaves the serial console"));
    }
    lines.push(Line::from("enter  connect"));
    lines.push(Line::from("esc    cancel"));

    let width = area.width.saturating_sub(8).min(60);
    let height = area.height.saturating_sub(2).min(lines.len() as u16 + 2);
    let popup_area = Rect {
        x: area.x + (area.width.saturating_sub(width)) / 2,
        y: area.y + (area.height.saturating_sub(height)) / 2,
        width,
        height,
    };

    frame.render_widget(Clear, popup_area);
    frame.render_widget(
        Paragraph::new(lines).block(
            Block::default()
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .title(" connect ")
                .title_alignment(Alignment::Center),
        ),
        popup_area,
    );
    popup_area
}

/// The popup that says why a connection to a domain did not work.
fn draw_connect_failed(
    frame: &mut Frame,
    config: &Config,
    domain: &str,
    reason: &str,
    area: Rect,
) -> Rect {
    let lines = vec![
        Line::from(Span::styled(
            format!("Cannot connect to {domain}"),
            Style::default()
                .fg(config.colors.color("warning"))
                .add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
        Line::from(reason.to_string()),
        Line::from(""),
        Line::from("esc    close"),
    ];
    let width = area.width.saturating_sub(8).min(70);
    // The reason takes the lines it wraps to, and one more since it wraps
    // between words.
    let wrapped = reason.chars().count() as u16 / width.saturating_sub(2).max(1) + 1;
    let height = area.height.saturating_sub(2).min(wrapped + 7);
    let popup_area = Rect {
        x: area.x + (area.width.saturating_sub(width)) / 2,
        y: area.y + (area.height.saturating_sub(height)) / 2,
        width,
        height,
    };

    frame.render_widget(Clear, popup_area);
    frame.render_widget(
        Paragraph::new(lines).wrap(Wrap { trim: true }).block(
            Block::default()
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .title(" connect ")
                .title_alignment(Alignment::Center),
        ),
        popup_area,
    );
    popup_area
}

/// The name of a key of the config, as the screen shows it.
fn key_name(spec: &str) -> &str {
    match spec {
        "Tab" => "tab",
        "BackTab" => "shift-tab",
        other => other,
    }
}

/// One line of the help popup: the key, then what it does.
fn key_line(key: &str, description: &str) -> Line<'static> {
    Line::from(format!("{key:<18}{description}"))
}

/// Render the UI at a fixed size and return the text, as it looks once the
/// layout has settled.
///
/// The left column is laid out with the widths the list measured on the last
/// frame, so the first frame of a new width lays the list out for the one
/// before it: a couple of frames are drawn to let the widths follow.
pub fn render_to_string(app: &mut App, config: &Config, width: u16, height: u16) -> String {
    render_once(app, config, width, height);
    render_once(app, config, width, height)
}

/// Render the UI at a fixed size and return the text of that one frame.
fn render_once(app: &mut App, config: &Config, width: u16, height: u16) -> String {
    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(width, height))
        .expect("build the test terminal");
    terminal
        .draw(|frame| draw(frame, app, config))
        .expect("draw into the test backend");
    buffer_to_string(terminal.backend().buffer())
}

/// The colour of the first cell of `needle` on the rendered screen.
///
/// The tests use this to check the colour of a line, which the text alone
/// does not show. `None` when the text is not on the screen.
pub fn colour_of(app: &mut App, config: &Config, needle: &str, height: u16) -> Option<Color> {
    let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(200, height))
        .expect("build the test terminal");
    terminal
        .draw(|frame| draw(frame, app, config))
        .expect("draw into the test backend");
    let buffer = terminal.backend().buffer();
    let text = buffer_to_string(buffer);
    for (y, line) in text.lines().enumerate() {
        if let Some(byte) = line.find(needle) {
            // The columns before the text, in chars, since the box drawing of
            // the borders takes three bytes each and one cell.
            let column = line[..byte].chars().count() as u16;
            return Some(buffer[(column, y as u16)].fg);
        }
    }
    None
}

/// Turn a ratatui buffer into text, one line per row.
fn buffer_to_string(buffer: &ratatui::buffer::Buffer) -> String {
    let mut out = String::new();
    for y in 0..buffer.area.height {
        let mut line = String::new();
        for x in 0..buffer.area.width {
            line.push_str(buffer[(x, y)].symbol());
        }
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::layout::Rect;

    #[test]
    fn the_events_panel_is_as_tall_as_its_events() {
        // The header and the bottom line take two rows of the screen.
        let area = Rect::new(0, 0, 160, 44);
        let floor = WIDTHS[..5].try_into().unwrap();

        // One event takes its line and the border, and the devices table has
        // the rows it needs.
        let one = panels(area, 1, 7, 3, 8, floor);
        assert_eq!(one.events.height, 3, "{one:?}");
        assert_eq!(one.devices.height, 8);

        // More events grow the panel up to the rows `-` and `=` set.
        let four = panels(area, 4, 7, 3, 8, floor);
        assert_eq!(four.events.height, 6, "{four:?}");
        let many = panels(area, 50, 7, 3, 8, floor);
        assert_eq!(many.events.height, 7, "{many:?}");
        let taller = panels(area, 50, 12, 3, 8, floor);
        assert_eq!(taller.events.height, 12, "{taller:?}");
        // The panel keeps its border and a line however far it is shrunk.
        let least = panels(area, 50, 1, 3, 8, floor);
        assert_eq!(least.events.height, 3, "{least:?}");

        // Without the events panel the table is alone beside the list.
        let hidden = panels(area, 0, 7, 3, 8, floor);
        assert_eq!(hidden.events.height, 0);
        assert_eq!(hidden.devices.height, 8);
    }

    #[test]
    fn the_panels_do_not_overlap() {
        let area = Rect::new(0, 0, 120, 24);
        let panels = panels(area, 3, 8, 3, 8, WIDTHS[..5].try_into().unwrap());

        // The list is in the left column, the events panel in the right one.
        assert!(panels.vms.x + panels.vms.width <= panels.events.x);
        assert_eq!(panels.events.x, panels.devices.x);
        // The charts run under both, over the whole width.
        assert_eq!(panels.charts.x, panels.vms.x);
        assert_eq!(panels.charts.width, area.width);
        assert!(panels.devices.bottom() <= panels.charts.y);
        assert_eq!(panels.charts.y, panels.vms.y + panels.vms.height);
        // The right column runs events and devices, downwards.
        assert_eq!(panels.events.y, panels.vms.y);
        assert_eq!(panels.devices.y, panels.events.y + panels.events.height);
    }

    #[test]
    fn a_row_inside_the_vm_list_is_a_domain() {
        // Tall enough for a second VM.
        let area = Rect::new(0, 0, 120, 40);
        let panels = panels(area, 0, 8, 3, 8, WIDTHS[..5].try_into().unwrap());

        // The first line is the border, then the column headings and the
        // blank line under them. The selected VM takes two lines and every
        // other one a single line.
        let row = |line: u16, selected| row_at(panels.vms, panels.vms.y + line, selected);
        assert_eq!(row(0, 1), None);
        assert_eq!(row(1, 1), None);
        assert_eq!(row(2, 1), None);
        assert_eq!(row(3, 1), Some(0));
        assert_eq!(row(4, 1), Some(1));
        assert_eq!(row(5, 1), Some(1));
        assert_eq!(row(6, 1), Some(2));
        assert_eq!(
            row_at(panels.vms, panels.vms.y + panels.vms.height - 1, 0),
            None
        );
    }

    #[test]
    fn a_shortage_larger_than_the_columns_leaves_them_empty() {
        assert_eq!(shortage([3; 8], 100), [0; 8]);
    }

    #[test]
    fn the_spare_width_is_shared_by_every_column() {
        let fixed = [6, 13, 7, 5, 6];
        let [_, _, _, _, _, memory, disk, net] = WIDTHS;
        let minimums = [6, 13, 7, 5, 6, memory, disk, net];
        // Two spare cells for each of the eight columns.
        let widths = list_widths(table_needs(minimums) + 16, fixed);
        let extra: Vec<u16> = widths.iter().zip(minimums).map(|(w, m)| w - m).collect();
        assert_eq!(extra, vec![2; 8], "{widths:?}");
    }

    #[test]
    fn a_long_address_wraps_where_its_groups_meet() {
        let address = "fd00:1234:5678:9abc:def0:1234:5678:9abc/64";
        let lines = wrapped(address, 20);
        assert_eq!(
            lines,
            ["fd00:1234:5678:9abc:", "def0:1234:5678:9abc/", "64"]
        );
        assert_eq!(wrapped("52:54:00:11:22:33", 20), ["52:54:00:11:22:33"]);
        // A word without a colon is cut where the room ends.
        assert_eq!(wrapped("abcdef", 4), ["abcd", "ef"]);
    }

    fn an_event(domain: &str, detail: &str) -> events::Event {
        events::error_event("qemu:///system", domain, detail, 0)
    }

    #[test]
    fn an_event_wraps_in_the_panel_it_is_drawn_in() {
        let detail = "the guest agent refused the command: guest-file-open is disabled";
        let event = an_event("web-01", detail);
        let columns = event_columns(&[&event]);

        // A wide panel shows the whole event on one line.
        let wide = event_lines(&event, columns, 200, 0);
        assert_eq!(wide.len(), 1, "{wide:?}");
        assert!(wide[0].contains(detail), "{wide:?}");

        // A panel of the usual width wraps the reason in its own column.
        let usual = event_lines(&event, columns, RIGHT_WIDTH, 0);
        let start = usual[0].find("the guest").expect("the reason");
        assert!(usual.len() > 1, "{usual:?}");
        for line in &usual[1..] {
            assert_eq!(line.len() - line.trim_start().len(), start, "{usual:?}");
        }

        // A narrow panel has the reason under the event.
        let narrow = event_lines(&event, columns, MIN_READINGS_WIDTH, 0);
        assert!(narrow[0].starts_with("system web-01 error "), "{narrow:?}");
        assert!(narrow[1].starts_with("  the guest agent"), "{narrow:?}");

        // Every line fits its panel, however narrow it is made.
        for width in [MIN_COLUMN_WIDTH, MIN_READINGS_WIDTH, RIGHT_WIDTH, 80, 200] {
            for line in event_lines(&event, columns, width, 0) {
                assert!(
                    line.chars().count() <= usize::from(width) - 2,
                    "the line fits the panel at {width}: {line:?}"
                );
            }
        }
    }

    #[test]
    fn text_wraps_at_its_spaces() {
        assert_eq!(wrapped_words("one two three", 7), ["one two", "three"]);
        // A word wider than the room is cut where the room ends.
        assert_eq!(wrapped_words("a abcdef b", 4), ["a", "abcd", "ef b"]);
        assert_eq!(wrapped_words("", 4), [""]);
    }

    #[test]
    fn a_shortage_takes_the_cells_no_text_needs_first() {
        let widths = shortage(WIDTHS, 3);
        assert_eq!(widths, NARROWER[0]);
    }

    #[test]
    fn a_row_outside_the_vm_list_is_nothing() {
        let area = Rect::new(0, 0, 120, 24);
        let panels = panels(area, 0, 8, 3, 8, WIDTHS[..5].try_into().unwrap());

        assert_eq!(
            row_at(panels.vms, panels.vms.y + panels.vms.height, 0),
            None
        );
        assert_eq!(row_at(panels.vms, 0, 0), None);
    }
}
