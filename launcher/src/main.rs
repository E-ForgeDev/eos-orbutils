extern crate event;
extern crate freedesktop_entry_parser;
extern crate libredox;
extern crate log;
extern crate orbclient;
extern crate orbfont;
extern crate redox_log;

use event::{user_data, EventQueue};
use libredox::data::TimeSpec;
use libredox::flag;
use log::{debug, error, info};
use redox_log::{OutputBuilder, RedoxLogger};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::io::AsRawFd;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::Ordering;
use std::{env, io, mem};

use orbclient::image::Image;
use orbclient::{Color, EventOption, Renderer, Window, WindowFlag, K_BKSP, K_ENTER, K_ESC};
use orbfont::Font;

use package::{IconSource, Package};
use theme::{
    panel, round_rect, ACCENT, BAR_COLOR, BAR_HIGHLIGHT_COLOR, LINE, MUTED, TEXT_COLOR,
    TEXT_HIGHLIGHT_COLOR,
};

mod package;
mod theme;
mod ui;

pub use ui::*;

/// Top of the menu's panel inside its window. The window is sized once for the longest
/// list; a shorter one is drawn against the bottom edge so the menu stays by the dock.
fn chooser_top(window_height: i32, header: i32, rows: usize) -> i32 {
    (window_height - header - rows as i32 * icon_small_size()).max(0)
}

/// Draw the Start chooser: an optional search box (top-level menu only) followed
/// by the package rows. `search` carries the live query so the box shows what's
/// been typed; row `selected` is highlighted (its index is into `packages`, not
/// counting the search-box header). `floating` is the Start menu: a rounded panel
/// on a transparent window.
fn draw_chooser(
    window: &mut Window,
    font: &Font,
    packages: &mut [Package],
    selected: i32,
    search: Option<&str>,
    floating: bool,
) {
    let (w, h) = (window.width() as i32, window.height() as i32);
    let isz = icon_small_size();
    let pad = dock_pad();
    let text_y = (isz - font_size()) / 2;

    let mut y = 0;
    if floating {
        let header = if search.is_some() { isz } else { 0 };
        y = chooser_top(h, header, packages.len());
        window.set(Color::rgba(0, 0, 0, 0));
        panel(window, (0, y), (w, h - y), 2 * pad);
    } else {
        window.set(BAR_COLOR);
    }

    // Search box header (top-level Start menu): filter the list as you type.
    if let Some(query) = search {
        window.rect(pad, y + isz - 1, (w - 2 * pad) as u32, 1, LINE);
        let (label, color) = if query.is_empty() {
            ("Szukaj aplikacji…".to_string(), MUTED)
        } else {
            (
                format!("{query}_  (wyniki: {})", packages.len()),
                TEXT_HIGHLIGHT_COLOR,
            )
        };
        font.render(&label, font_size() as f32)
            .draw(window, 2 * pad, y + text_y, color);
        y += isz;
    }

    for (i, package) in packages.iter_mut().enumerate() {
        if i as i32 == selected {
            round_rect(
                window,
                (pad / 2, y + 1),
                (w - pad, isz - 2),
                pad,
                BAR_HIGHLIGHT_COLOR,
            );
        }

        let image = package.icon_small.image();
        window.image(pad, y, image.width(), image.height(), image.data());

        font.render(&package.name, font_size() as f32).draw(
            window,
            isz + 2 * pad,
            y + text_y,
            if i as i32 == selected {
                TEXT_HIGHLIGHT_COLOR
            } else {
                TEXT_COLOR
            },
        );

        y += isz;
    }

    window.sync();
}

/// The local timezone offset from UTC, in seconds east of UTC (positive = ahead).
/// Read from `/etc/tz-offset` (a plain integer — E-OS's simple, tz-database-free
/// form; a distinct path so it never clashes with Debian's zone-*name* file),
/// falling back to a numeric `TZ` env (`+02:00`, `-0500`, `+2`, `UTC+2`); 0 (UTC)
/// if unset. A fixed offset has no DST; it is used only when no zone is set.
fn tz_offset_secs() -> i64 {
    if let Ok(s) = std::fs::read_to_string("/etc/tz-offset") {
        if let Ok(v) = s.trim().parse::<i64>() {
            return v;
        }
    }
    if let Ok(tz) = std::env::var("TZ") {
        if let Some(v) = parse_tz_offset(tz.trim()) {
            return v;
        }
    }
    0
}

/// Parse a numeric UTC offset like `+02:00`, `-0500`, `+2` or `UTC+2` into seconds.
fn parse_tz_offset(s: &str) -> Option<i64> {
    let s = s.trim_start_matches("UTC").trim_start_matches("GMT");
    let (sign, rest) = match s.strip_prefix('-') {
        Some(r) => (-1_i64, r),
        None => (1, s.strip_prefix('+').unwrap_or(s)),
    };
    if rest.is_empty() {
        return None;
    }
    let (hh, mm) = match rest.split_once(':') {
        Some((h, m)) => (h, m),
        None if rest.len() >= 3 => rest.split_at(rest.len() - 2),
        None => (rest, "0"),
    };
    let h: i64 = hh.parse().ok()?;
    let m: i64 = mm.parse().ok()?;
    Some(sign * (h * 3600 + m * 60))
}

/// Break an absolute time (seconds since the Unix epoch) into a civil
/// `(year, month, day, hour, minute)`. Pure integer math — Howard Hinnant's
/// days-from-civil inverse — so the launcher needs no calendar crate.
fn civil_from_epoch(secs: i64) -> (i64, u32, u32, u32, u32) {
    let rem = secs.rem_euclid(86_400);
    let hour = (rem / 3600) as u32;
    let min = ((rem % 3600) / 60) as u32;
    let z = secs.div_euclid(86_400) + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097; // day-of-era [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // day-of-year [0, 365]
    let mp = (5 * doy + 2) / 153; // month-of-year, Mar=0 [0, 11]
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32; // [1, 31]
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32; // [1, 12]
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    (y, m, d, hour, min)
}

/// Local `(month, day, hour, minute)` in the zone that `/etc/localtime` links to, summer
/// time included. The C library holds the zone rules and reads only the link's target, so
/// the target does not have to exist. `None` when no zone is set.
fn zone_time(secs: i64) -> Option<(u32, u32, u32, u32)> {
    std::fs::read_link("/etc/localtime").ok()?;
    let secs = secs as libc::time_t;
    // SAFETY: `tm` is plain data, and `localtime_r` only writes to the `tm` it is given.
    let tm = unsafe {
        let mut tm: libc::tm = mem::zeroed();
        if libc::localtime_r(&secs, &mut tm).is_null() {
            return None;
        }
        tm
    };
    Some((
        tm.tm_mon as u32 + 1,
        tm.tm_mday as u32,
        tm.tm_hour as u32,
        tm.tm_min as u32,
    ))
}

/// The clock as the top bar shows it, for example `29 grudnia, 03:31`.
fn clock_text(month: u32, day: u32, hour: u32, min: u32) -> String {
    const MONTHS: [&str; 12] = [
        "stycznia",
        "lutego",
        "marca",
        "kwietnia",
        "maja",
        "czerwca",
        "lipca",
        "sierpnia",
        "września",
        "października",
        "listopada",
        "grudnia",
    ];
    let name = MONTHS[(month.clamp(1, 12) - 1) as usize];
    format!("{day} {name}, {hour:02}:{min:02}")
}

/// Width of a dock with `slots` icons.
fn dock_width(slots: usize) -> i32 {
    dock_pad() + slots as i32 * (icon_size() + dock_pad())
}

/// Left edge of dock icon number `slot`.
fn slot_x(slot: usize) -> i32 {
    dock_pad() + slot as i32 * (icon_size() + dock_pad())
}

/// The dock icon under `(x, y)`, or -1.
fn slot_at(x: i32, y: i32, slots: usize) -> i32 {
    if y < 0 || y >= dock_height() {
        return -1;
    }
    (0..slots)
        .find(|&slot| x >= slot_x(slot) && x < slot_x(slot) + icon_size())
        .map_or(-1, |slot| slot as i32)
}

/// Repaint every opaque-enough pixel in `color`, keeping its alpha.
fn tint(icon: &mut Image, color: Color) {
    for pixel in icon.data_mut() {
        *pixel = Color::rgba(color.r(), color.g(), color.b(), pixel.a());
    }
}

/// The dock (centred, along the bottom edge) and the bar along the top edge.
struct Bar {
    children: Vec<(String, Child)>,
    packages: Vec<Package>,
    start: Option<Image>,
    tray: Vec<Option<Image>>,
    start_packages: Vec<Package>,
    category_packages: BTreeMap<String, Vec<Package>>,
    /// Every launchable app, flat — the pool the Start-menu search filters over.
    all_apps: Vec<Package>,
    font: Font,
    width: u32,
    height: u32,
    /// The dock. Slot 0 is Start, slots 1..=n are the applications.
    window: Window,
    top_window: Window,
    selected: i32,
    selected_window: Window,
    time: String,
    /// The tray's clickable x-span `(left, right)` in the top bar.
    tray_region: (i32, i32),
}

impl Bar {
    fn new(width: u32, height: u32) -> Bar {
        let all_packages = get_packages();
        // A flat copy of every app before the category split, for search.
        let all_apps = all_packages.clone();

        // Handle packages with categories
        let mut root_packages = Vec::new();
        let mut category_packages = BTreeMap::<String, Vec<Package>>::new();
        for package in all_packages {
            if package.categories.is_empty() {
                // Packages without a category go on the bar
                root_packages.push(package);
            } else {
                // Packages with a category are collected
                //TODO: since this clones the package, use an Arc to prevent icon reloads?
                for category in package.categories.iter() {
                    match category_packages.get_mut(category) {
                        Some(packages) => {
                            packages.push(package.clone());
                        }
                        None => {
                            category_packages.insert(category.clone(), vec![package.clone()]);
                        }
                    }
                }
            }
        }

        // Sort root packages by ID
        root_packages.sort_by(|a, b| a.id.cmp(&b.id));

        let mut start_packages = Vec::new();

        for (category, packages) in category_packages.iter_mut() {
            start_packages.push({
                let mut package = Package::new();
                package.name = category_label(category).to_string();
                let icon = format!("{}/icons/mimetypes/inode-directory.png", UI_PATH);
                package.icon.source = IconSource::Path(icon.clone().into());
                package.icon_small.source = IconSource::Path(icon.into());
                package.exec = format!("category={}", category);
                package
            });

            packages.push({
                let mut package = Package::new();
                package.name = "Wstecz".to_string();
                let icon = format!("{}/icons/mimetypes/inode-directory.png", UI_PATH);
                package.icon.source = IconSource::Path(icon.clone().into());
                package.icon_small.source = IconSource::Path(icon.into());
                package.exec = "exit".to_string();
                package
            });
        }

        start_packages.push({
            let mut package = Package::new();
            package.name = "Wyloguj".to_string();
            let icon = format!("{}/icons/actions/system-log-out.png", UI_PATH);
            package.icon.source = IconSource::Path(icon.clone().into());
            package.icon_small.source = IconSource::Path(icon.into());
            package.exec = "exit".to_string();
            package
        });

        let flags = [
            WindowFlag::Async,
            WindowFlag::Borderless,
            WindowFlag::Transparent,
        ];
        let open = |w: i32, h: i32| {
            Window::new_flags(0, height as i32, w as u32, h as u32, "", &flags)
                .expect("launcher: failed to open window")
        };
        let dock_w = dock_width(root_packages.len() + 1);

        let tray = ["net", "vol", "set"]
            .iter()
            .map(|name| {
                let path = format!("{}/icons/status/tray-{}.png", UI_PATH, name);
                let size = (top_bar_height() * 9 / 16) as u32;
                let mut icon = Image::from_path(path).ok()?.resize(
                    size,
                    size,
                    orbclient::image::ResizeType::Lanczos3,
                );
                tint(&mut icon, TEXT_COLOR);
                Some(icon)
            })
            .collect();

        let mut bar = Bar {
            children: Vec::new(),
            packages: root_packages,
            start: load_icon(&format!("{}/icons/places/start-here.png", UI_PATH)),
            tray,
            start_packages,
            category_packages,
            all_apps,
            font: Font::find(Some("Sans"), None, None).unwrap(),
            width,
            height,
            window: open(dock_w, dock_height()),
            top_window: open(width as i32, top_bar_height()),
            selected: -1,
            selected_window: open(chooser_width() as i32, font_size() + 2 * dock_pad()),
            time: String::new(),
            tray_region: (0, 0),
        };
        bar.place(width, height);
        bar
    }

    /// Put both bars where they belong on a `width` x `height` screen.
    fn place(&mut self, width: u32, height: u32) {
        self.width = width;
        self.height = height;
        self.window.set_pos(
            (width as i32 - self.window.width() as i32) / 2,
            height as i32 - dock_height() - dock_pad(),
        );
        self.top_window.set_pos(0, 0);
        self.top_window.set_size(width, top_bar_height() as u32);
        self.hide_label();
    }

    fn slots(&self) -> usize {
        self.packages.len() + 1
    }

    /// Park the name label below the screen.
    fn hide_label(&mut self) {
        self.selected_window.set_pos(0, self.height as i32);
    }

    /// Show the name of the icon under the pointer, centred above it.
    fn show_label(&mut self, name: &str, slot: usize) {
        let text = self.font.render(name, font_size() as f32);
        let (w, h) = (
            self.selected_window.width() as i32,
            self.selected_window.height() as i32,
        );
        let label_w = (text.width() as i32 + 2 * dock_pad()).min(w);
        let x = (w - label_w) / 2;
        self.selected_window.set(Color::rgba(0, 0, 0, 0));
        panel(&mut self.selected_window, (x, 0), (label_w, h), dock_pad());
        text.draw(
            &mut self.selected_window,
            x + dock_pad(),
            (h - text.height() as i32) / 2,
            TEXT_COLOR,
        );
        self.selected_window.sync();
        self.selected_window.set_pos(
            self.window.x() + slot_x(slot) + icon_size() / 2 - w / 2,
            self.window.y() - h - dock_pad(),
        );
    }

    /// Read the clock; true when the text on the bar has to change.
    fn update_time(&mut self) -> bool {
        let time = libredox::call::clock_gettime(flag::CLOCK_REALTIME)
            .expect("launcher: failed to read time");

        let (month, day, hour, min) = zone_time(time.tv_sec).unwrap_or_else(|| {
            let (_, month, day, hour, min) = civil_from_epoch(time.tv_sec + tz_offset_secs());
            (month, day, hour, min)
        });
        let text = clock_text(month, day, hour, min);
        let changed = text != self.time;
        self.time = text;
        changed
    }

    fn draw(&mut self) {
        self.draw_top();
        self.draw_dock();
    }

    /// The top bar: system name, clock in the middle, status tray on the right.
    fn draw_top(&mut self) {
        let (w, h) = (self.top_window.width() as i32, top_bar_height());
        self.top_window.set(BAR_COLOR);
        self.top_window.rect(0, h - 1, w as u32, 1, LINE);

        let size = font_size() as f32;
        let name = self.font.render("E-OS", size);
        let ty = (h - name.height() as i32) / 2;
        name.draw(&mut self.top_window, 2 * dock_pad(), ty, ACCENT);

        let clock = self.font.render(&self.time, size);
        let ty = (h - clock.height() as i32) / 2;
        clock.draw(
            &mut self.top_window,
            (w - clock.width() as i32) / 2,
            ty,
            TEXT_COLOR,
        );

        let right = w - dock_pad();
        let mut x = right;
        for icon in self.tray.iter().rev().flatten() {
            x -= icon.width() as i32;
            let y = (h - icon.height() as i32) / 2;
            self.top_window
                .image(x, y, icon.width(), icon.height(), icon.data());
            x -= dock_pad();
        }
        // A click on this span opens Settings.
        self.tray_region = (x, right);

        self.top_window.sync();
    }

    fn draw_dock(&mut self) {
        self.window.set(Color::rgba(0, 0, 0, 0));
        let size = (self.window.width() as i32, dock_height());
        panel(&mut self.window, (0, 0), size, dock_height() / 3);

        let y = dock_pad();
        let half = dock_pad() / 2;
        if self.selected >= 0 {
            let side = icon_size() + 2 * half;
            round_rect(
                &mut self.window,
                (slot_x(self.selected as usize) - half, y - half),
                (side, side),
                dock_pad() + half,
                BAR_HIGHLIGHT_COLOR,
            );
        }

        if let Some(start) = self.start.as_ref() {
            self.window
                .image(slot_x(0), y, start.width(), start.height(), start.data());
        }

        for (i, package) in self.packages.iter_mut().enumerate() {
            let x = slot_x(i + 1);
            let image = package.icon.image();
            self.window
                .image(x, y, image.width(), image.height(), image.data());

            // A dot under every application the dock has started.
            if self.children.iter().any(|(exec, _)| exec == &package.exec) {
                let dot = (half, half);
                let at = (x + (icon_size() - dot.0) / 2, y + icon_size() + half / 2);
                round_rect(&mut self.window, at, dot, half, ACCENT);
            }
        }

        self.window.sync();

        if self.selected > 0 {
            let slot = self.selected as usize;
            let name = self.packages[slot - 1].name.clone();
            self.show_label(&name, slot);
        }
    }

    fn start_window(&mut self, category_opt: Option<&String>) -> Option<String> {
        // Search only makes sense on the top-level Start menu; a category submenu
        // keeps its plain list. Work off owned clones so switching between the
        // category view and flat search results needs no borrow juggling.
        let searchable = category_opt.is_none();
        let level: Vec<Package> = match category_opt {
            Some(category) => self.category_packages.get(category)?.clone(),
            None => self.start_packages.clone(),
        };
        let all_apps: &mut [Package] = if searchable {
            &mut self.all_apps
        } else {
            &mut []
        };
        let app_count = all_apps.len();

        // Empty query → the category/level list; non-empty → every app whose name
        // contains the query (case-insensitive).
        let mut build_view = |query: &str| -> Vec<Package> {
            if !searchable || query.is_empty() {
                level.clone()
            } else {
                let q = query.to_lowercase();
                all_apps
                    .iter_mut()
                    .filter(|p| p.name.to_lowercase().contains(&q))
                    .map(|p| {
                        // Load into the original, so the next keystroke finds it ready.
                        p.icon_small.image();
                        p.clone()
                    })
                    .collect()
            }
        };

        // One window, created ONCE and never resized or recreated — so it keeps
        // focus and stays open while you type (resizing clipped results; recreating
        // dropped focus and closed the menu). It's sized for the worst case (the
        // search box + every app, or the category list), so no result ever clips;
        // draw_chooser paints the current rows top-anchored and fills the rest.
        // `header_h` offsets hit-testing past the search box.
        let header_h = if searchable { icon_small_size() } else { 0 };
        let body_rows = if searchable {
            app_count.max(level.len())
        } else {
            level.len()
        };
        let room = self.height as i32 - top_bar_height() - dock_reserve() - dock_pad();
        let h = (header_h + body_rows as i32 * icon_small_size())
            .min(room)
            .max(icon_small_size());

        let mut query = String::new();
        let mut view = build_view(&query);
        let mut start_window = Window::new_flags(
            self.window.x(),
            self.window.y() - dock_pad() - h,
            chooser_width(),
            h as u32,
            "Start",
            &[WindowFlag::Borderless, WindowFlag::Transparent],
        )
        .unwrap();

        let mut selected = -1;
        let mut mouse_y = 0;
        let mut mouse_left = false;
        let mut last_mouse_left = false;
        draw_chooser(
            &mut start_window,
            &self.font,
            &mut view,
            selected,
            if searchable {
                Some(query.as_str())
            } else {
                None
            },
            true,
        );
        'start_choosing: loop {
            for event in start_window.events() {
                let mut relayout = false;
                let redraw = match event.to_option() {
                    EventOption::Mouse(mouse_event) => {
                        mouse_y = mouse_event.y;
                        true
                    }
                    EventOption::Button(button_event) => {
                        mouse_left = button_event.left;
                        true
                    }
                    EventOption::Key(key_event) if key_event.pressed => {
                        match key_event.scancode {
                            K_ESC => break 'start_choosing,
                            K_BKSP if searchable => {
                                query.pop();
                                relayout = true;
                            }
                            K_ENTER if searchable => {
                                // Launch the highlighted result, else the first.
                                let idx = if selected >= 0 { selected as usize } else { 0 };
                                if let Some(p) = view.get(idx) {
                                    return Some(p.exec.to_string());
                                }
                            }
                            _ => {}
                        }
                        relayout
                    }
                    // Orbital delivers printable characters as a separate TextInput
                    // event (a Key event carries only the scancode), so the search
                    // query is fed from here, not from key_event.character.
                    EventOption::TextInput(text_input) if searchable => {
                        let c = text_input.character;
                        if !c.is_control() && c != '\0' {
                            query.push(c);
                            relayout = true;
                        }
                        relayout
                    }
                    EventOption::Focus(focus_event) => {
                        if !focus_event.focused {
                            break 'start_choosing;
                        } else {
                            false
                        }
                    }
                    EventOption::Quit(_) => break 'start_choosing,
                    _ => false,
                };

                // Query changed: rebuild the visible list and repaint in place (the
                // window is fixed-size and always tall enough for every result).
                if relayout {
                    view = build_view(&query);
                    selected = -1;
                    draw_chooser(
                        &mut start_window,
                        &self.font,
                        &mut view,
                        selected,
                        if searchable {
                            Some(query.as_str())
                        } else {
                            None
                        },
                        true,
                    );
                    continue;
                }

                if redraw {
                    // Rows begin below the search-box header.
                    let mut now_selected = -1;
                    let mut y = chooser_top(h, header_h, view.len()) + header_h;
                    for j in 0..view.len() {
                        if mouse_y >= y && mouse_y < y + icon_small_size() {
                            now_selected = j as i32;
                        }
                        y += icon_small_size();
                    }

                    if now_selected != selected {
                        selected = now_selected;
                        draw_chooser(
                            &mut start_window,
                            &self.font,
                            &mut view,
                            selected,
                            if searchable {
                                Some(query.as_str())
                            } else {
                                None
                            },
                            true,
                        );
                    }

                    if mouse_left && !last_mouse_left {
                        let mut y = chooser_top(h, header_h, view.len()) + header_h;
                        for package_i in 0..view.len() {
                            if mouse_y >= y && mouse_y < y + icon_small_size() {
                                return Some(view[package_i].exec.to_string());
                            }
                            y += icon_small_size();
                        }
                    }

                    last_mouse_left = mouse_left;
                }
            }
        }
        None
    }

    fn spawn(&mut self, exec: String) {
        match exec_to_command(&exec, None) {
            Some(mut command) => match command.spawn() {
                Ok(child) => {
                    self.children.push((exec, child));
                    self.draw_dock();
                }
                Err(err) => error!("failed to spawn {}: {}", exec, err),
            },
            None => error!("failed to parse {}", exec),
        }
    }
}

fn bar_main(width: u32, height: u32) -> io::Result<()> {
    let mut bar = Bar::new(width, height);

    // The desktop icon layer goes first: wait for its DESKTOP-READY line so its
    // Back window exists before the wallpaper's (orbital keeps creation order
    // among Back windows — earlier = closer to the viewer). Both stay direct
    // children of the bar so logout kills them.
    let mut _desktop_stdout = None;
    match Command::new("desktop").stdout(Stdio::piped()).spawn() {
        Ok(mut child) => {
            if let Some(stdout) = child.stdout.take() {
                let mut reader = BufReader::new(stdout);
                let mut line = String::new();
                loop {
                    line.clear();
                    match reader.read_line(&mut line) {
                        Ok(0) => break,
                        Ok(_) => {
                            if line.contains("DESKTOP-READY") {
                                break;
                            }
                        }
                        Err(_) => break,
                    }
                }
                // keep the pipe open for the session: desktop logs to stdout
                // and a closed pipe would turn its prints into panics
                _desktop_stdout = Some(reader.into_inner());
            }
            bar.children.push(("desktop".to_string(), child));
        }
        Err(err) => error!("failed to launch desktop: {}", err),
    }

    match Command::new("background").spawn() {
        Ok(child) => bar.children.push(("background".to_string(), child)),
        Err(err) => error!("failed to launch background: {}", err),
    }

    // The notification daemon (shows toasts from `eos-notify`).
    match Command::new("eos-notifyd").spawn() {
        Ok(child) => bar.children.push(("eos-notifyd".to_string(), child)),
        Err(err) => error!("failed to launch eos-notifyd: {}", err),
    }

    user_data! {
        enum Event {
            Time,
            Window,
            Top,
        }
    }
    let event_queue = EventQueue::<Event>::new().expect("launcher: failed to create event queue");

    let mut time_file = File::open(&format!("/scheme/time/{}", flag::CLOCK_MONOTONIC))?;

    event_queue
        .subscribe(
            time_file.as_raw_fd() as usize,
            Event::Time,
            event::EventFlags::READ,
        )
        .expect("launcher: failed to subscribe to timer");
    event_queue
        .subscribe(
            bar.window.as_raw_fd() as usize,
            Event::Window,
            event::EventFlags::READ,
        )
        .expect("launcher: failed to subscribe to the dock");
    event_queue
        .subscribe(
            bar.top_window.as_raw_fd() as usize,
            Event::Top,
            event::EventFlags::READ,
        )
        .expect("launcher: failed to subscribe to the top bar");

    let mut mouse_x = -1;
    let mut mouse_y = -1;
    let mut mouse_left = false;
    let mut last_mouse_left = false;
    let mut top_x = -1;
    let mut top_left = false;

    bar.update_time();
    bar.draw();

    let all_events = [Event::Time, Event::Window, Event::Top].into_iter();

    'events: for event in all_events
        .chain(event_queue.map(|e| e.expect("launcher: failed to get next event").user_data))
    {
        match event {
            Event::Time => {
                let mut time_buf = [0_u8; core::mem::size_of::<TimeSpec>()];
                if time_file.read(&mut time_buf)? < mem::size_of::<TimeSpec>() {
                    continue;
                }

                let mut children_changed = false;
                let mut i = 0;
                while i < bar.children.len() {
                    let remove = match bar.children[i].1.try_wait() {
                        Ok(None) => false,
                        Ok(Some(status)) => {
                            info!(
                                "{} ({}) exited with {}",
                                bar.children[i].0,
                                bar.children[i].1.id(),
                                status
                            );
                            true
                        }
                        Err(err) => {
                            error!(
                                "failed to wait for {} ({}): {}",
                                bar.children[i].0,
                                bar.children[i].1.id(),
                                err
                            );
                            true
                        }
                    };
                    if remove {
                        bar.children.remove(i);
                        children_changed = true;
                    } else {
                        i += 1;
                    }
                }

                loop {
                    let mut status = 0;
                    let pid = wait(&mut status)?;
                    if pid == 0 {
                        break;
                    }
                }

                if bar.update_time() {
                    bar.draw_top();
                }
                if children_changed {
                    bar.draw_dock();
                }
                // Finding and rendering an icon is slow, so get the search results'
                // icons ready one per tick instead of all on the first keystroke.
                if let Some(app) = bar.all_apps.iter_mut().find(|a| !a.icon_small.is_loaded()) {
                    app.icon_small.image();
                }

                match libredox::data::timespec_from_mut_bytes(&mut time_buf) {
                    time => {
                        time.tv_sec += 1;
                        time.tv_nsec = 0;
                    }
                }
                time_file.write(&time_buf)?;
            }
            Event::Window => {
                for event in bar.window.events() {
                    //TODO: remove hack for super event
                    if event.code >= 0x1000_0000 {
                        let mut super_event = event;
                        super_event.code -= 0x1000_0000;

                        //TODO: configure super keybindings
                        let event_option = super_event.to_option();
                        debug!("launcher: super {:?}", event_option);
                        match event_option {
                            EventOption::Key(key_event) => match key_event.scancode {
                                orbclient::K_B => {
                                    if key_event.pressed {
                                        bar.spawn("netsurf-fb".to_string());
                                    }
                                }
                                orbclient::K_F => {
                                    if key_event.pressed {
                                        bar.spawn("cosmic-files".to_string());
                                    }
                                }
                                orbclient::K_T => {
                                    if key_event.pressed {
                                        bar.spawn("cosmic-term".to_string());
                                    }
                                }
                                _ => (),
                            },
                            _ => (),
                        }

                        continue;
                    }

                    let redraw = match event.to_option() {
                        EventOption::Mouse(mouse_event) => {
                            mouse_x = mouse_event.x;
                            mouse_y = mouse_event.y;
                            true
                        }
                        EventOption::Button(button_event) => {
                            mouse_left = button_event.left;
                            true
                        }
                        EventOption::Screen(screen_event) => {
                            bar.place(screen_event.width, screen_event.height);
                            bar.selected = -1;
                            bar.draw();
                            true
                        }
                        EventOption::Hover(hover_event) => {
                            if hover_event.entered {
                                false
                            } else {
                                mouse_x = -1;
                                mouse_y = -1;
                                true
                            }
                        }
                        EventOption::Quit(_) => break 'events,
                        _ => false,
                    };

                    if redraw {
                        let now_selected = slot_at(mouse_x, mouse_y, bar.slots());
                        if now_selected != bar.selected {
                            bar.selected = now_selected;
                            bar.hide_label();
                            bar.draw_dock();
                        }

                        if mouse_left && !last_mouse_left {
                            let mut i = 0;

                            if i == bar.selected {
                                let mut category_opt = None;
                                while let Some(exec) = bar.start_window(category_opt.as_ref()) {
                                    if exec.starts_with("category=") {
                                        let category = &exec[9..];
                                        category_opt = Some(category.to_string());
                                    } else if exec == "exit" {
                                        if category_opt.is_some() {
                                            category_opt = None;
                                        } else {
                                            break 'events;
                                        }
                                    } else {
                                        bar.spawn(exec);
                                        break;
                                    }
                                }
                            }
                            i += 1;

                            for package_i in 0..bar.packages.len() {
                                if i == bar.selected {
                                    let exec = bar.packages[package_i].exec.clone();
                                    bar.spawn(exec);
                                }
                                i += 1;
                            }
                        }

                        last_mouse_left = mouse_left;
                    }
                }
            }
            Event::Top => {
                for event in bar.top_window.events() {
                    match event.to_option() {
                        EventOption::Mouse(mouse_event) => top_x = mouse_event.x,
                        EventOption::Button(button_event) => {
                            // Clicking the status tray opens Settings.
                            let pressed = button_event.left && !top_left;
                            top_left = button_event.left;
                            if pressed && top_x >= bar.tray_region.0 && top_x < bar.tray_region.1 {
                                bar.spawn("eos-settings".to_string());
                            }
                        }
                        EventOption::Quit(_) => break 'events,
                        _ => (),
                    }
                }
            }
        }
    }

    debug!("Launcher exiting, killing {} children", bar.children.len());
    for (exec, child) in bar.children.iter_mut() {
        let pid = child.id();
        match child.kill() {
            Ok(()) => debug!("Successfully killed child: {}", pid),
            Err(err) => error!("failed to kill {} ({}): {}", exec, pid, err),
        }
        match child.wait() {
            Ok(status) => info!("{} ({}) exited with {}", exec, pid, status),
            Err(err) => error!("failed to wait for {} ({}): {}", exec, pid, err),
        }
    }

    // kill any descendents of one of the children killed above that are still running
    debug!("Launcher exiting, reaping all zombie processes");
    let mut status = 0;
    loop {
        match wait(&mut status) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
    }

    Ok(())
}

fn chooser_main(paths: env::Args) {
    for ref path in paths.skip(1) {
        let mut packages = get_packages();

        packages.retain(|package| -> bool {
            for accept in package.accepts.iter() {
                if (accept.starts_with('*') && path.ends_with(&accept[1..]))
                    || (accept.ends_with('*') && path.starts_with(&accept[..accept.len() - 1]))
                {
                    return true;
                }
            }
            false
        });

        if packages.len() > 1 {
            let mut window = Window::new(
                -1,
                -1,
                chooser_width(),
                packages.len() as u32 * icon_small_size() as u32,
                path,
            )
            .expect("launcher: failed to open window");
            let font = Font::find(Some("Sans"), None, None).expect("launcher: failed to open font");

            let mut selected = -1;
            let mut mouse_y = 0;
            let mut mouse_left = false;
            let mut last_mouse_left = false;

            draw_chooser(&mut window, &font, &mut packages, selected, None, false);
            'choosing: loop {
                for event in window.events() {
                    let redraw = match event.to_option() {
                        EventOption::Mouse(mouse_event) => {
                            mouse_y = mouse_event.y;
                            true
                        }
                        EventOption::Button(button_event) => {
                            mouse_left = button_event.left;
                            true
                        }
                        EventOption::Quit(_) => break 'choosing,
                        _ => false,
                    };

                    if redraw {
                        let mut now_selected = -1;

                        let mut y = 0;
                        for (i, _package) in packages.iter().enumerate() {
                            if mouse_y >= y && mouse_y < y + icon_size() {
                                now_selected = i as i32;
                            }
                            y += icon_small_size();
                        }

                        if now_selected != selected {
                            selected = now_selected;
                            draw_chooser(&mut window, &font, &mut packages, selected, None, false);
                        }

                        if !mouse_left && last_mouse_left {
                            let mut y = 0;
                            for package in packages.iter() {
                                if mouse_y >= y && mouse_y < y + icon_small_size() {
                                    spawn_exec(&package.exec, Some(&path));
                                    break 'choosing;
                                }
                                y += icon_small_size();
                            }
                        }

                        last_mouse_left = mouse_left;
                    }
                }
            }
        } else if let Some(package) = packages.get(0) {
            spawn_exec(&package.exec, Some(&path));
        } else {
            error!("no application found for '{}'", path);
        }
    }
}

fn start_logging() {
    if let Err(e) = RedoxLogger::new()
        .with_output(
            OutputBuilder::stdout()
                .with_filter(log::LevelFilter::Warn)
                .with_ansi_escape_codes()
                .build(),
        )
        .with_process_name("launcher".into())
        .enable()
    {
        eprintln!("Launcher could not start logging: {}", e);
    }
}

fn main() -> Result<(), String> {
    start_logging();

    let (width, height) = orbclient::get_display_size()?;
    SCALE.store((height as isize / 1600) + 1, Ordering::Relaxed);
    let paths = env::args();
    if paths.len() > 1 {
        chooser_main(paths);
    } else {
        bar_main(width, height).map_err(|e| e.to_string())?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_uses_the_genitive_month() {
        assert_eq!(clock_text(12, 29, 3, 31), "29 grudnia, 03:31");
        assert_eq!(clock_text(1, 1, 0, 5), "1 stycznia, 00:05");
    }

    #[test]
    fn every_dock_icon_is_hit_and_the_gaps_are_not() {
        for slot in 0..6 {
            assert_eq!(slot_at(slot_x(slot), 10, 6), slot as i32);
            assert_eq!(slot_at(slot_x(slot) + icon_size() - 1, 10, 6), slot as i32);
            assert_eq!(slot_at(slot_x(slot) + icon_size(), 10, 6), -1);
        }
        assert_eq!(slot_at(slot_x(6), 10, 6), -1);
        assert_eq!(slot_at(slot_x(0), dock_height(), 6), -1);
        assert_eq!(slot_x(5) + icon_size() + dock_pad(), dock_width(6));
    }

    #[test]
    fn short_menus_sit_at_the_bottom_and_long_ones_never_start_above_the_window() {
        assert_eq!(chooser_top(640, 32, 3), 640 - 4 * icon_small_size());
        assert_eq!(chooser_top(100, 32, 30), 0);
    }
}

/// The name a menu category is shown under. The category itself stays as the specification
/// spells it, because packages are matched by it.
fn category_label(category: &str) -> &str {
    match category {
        "Development" => "Programowanie",
        "Education" => "Edukacja",
        "Games" => "Gry",
        "Graphics" => "Grafika",
        "Network" => "Internet",
        "Office" => "Biuro",
        "Science" => "Nauka",
        "Settings" => "Ustawienia",
        "Utility" => "Narzędzia",
        _ => category,
    }
}
