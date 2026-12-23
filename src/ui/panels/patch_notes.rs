//! Patch notes and updates in the app (the bell): whether a new version is
//! waiting, a button to restart into it, and the notes for the latest
//! versions (from the release when one was seen, else the notes built into
//! this version).

use std::cell::RefCell;
use std::time::Duration;

use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{Box as GtkBox, Button, CssProvider, Label, Orientation, ScrolledWindow, Window};

use crate::services::updater;

/// The notes shipped with this build.
const CHANGELOG: &str = include_str!("../../../CHANGELOG.md");

const CSS: &str = r#"
window.bgt-notes { background-color: #0e1016; color: #e8eaf0; }
.bgt-notes .state { font-size: 10pt; font-weight: 600; }
.bgt-notes .state.ready { color: #7be3a3; }
.bgt-notes .ver { font-size: 18pt; font-weight: 600; }
.bgt-notes .muted { color: #9097a6; font-size: 9.5pt; }
.bgt-notes .head { font-size: 13pt; font-weight: 700; margin-top: 14px; }
.bgt-notes .body { font-size: 10pt; color: #d5d8e0; }
.bgt-notes button.primary { background: #5bd68a; color: #0b1a10; font-weight: 700; border-radius: 9px; padding: 6px 14px; border: none; }
.bgt-notes button { border-radius: 9px; }
.bgt-notes .top { padding: 16px 18px; border-bottom: 1px solid #1f2330; }
.bgt-notes .notes { padding: 6px 18px 18px 18px; }
"#;

thread_local! {
    static OPEN: RefCell<Option<glib::WeakRef<Window>>> = const { RefCell::new(None) };
}

/// Sections of the notes as (title, body), newest first.
pub fn sections(markdown: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for line in markdown.lines() {
        if let Some(t) = line.strip_prefix("## ") {
            out.push((t.trim().to_string(), String::new()));
        } else if let Some((_, body)) = out.last_mut() {
            body.push_str(line);
            body.push('\n');
        }
    }
    out
}

/// Markdown to Pango markup, enough for the notes: bullets, **bold**,
/// `code`; pictures and links' targets left out.
pub fn to_markup(md: &str) -> String {
    let mut out = String::new();
    for raw in md.lines() {
        let line = raw.trim_end();
        if line.trim_start().starts_with("![") {
            continue;
        }
        if let Some(h) = line.strip_prefix("### ") {
            out.push_str(&format!("\n<b><big>{}</big></b>\n", glib::markup_escape_text(h)));
            continue;
        }
        let (indent, text) = match line.trim_start().strip_prefix("- ") {
            Some(t) => ("• ", t),
            None => ("", line.trim_start()),
        };
        let escaped = glib::markup_escape_text(text).to_string();
        let mut s = String::new();
        let mut bold = false;
        let mut code = false;
        let mut rest = escaped.as_str();
        while !rest.is_empty() {
            if let Some(r) = rest.strip_prefix("**") {
                s.push_str(if bold { "</b>" } else { "<b>" });
                bold = !bold;
                rest = r;
            } else if let Some(r) = rest.strip_prefix('`') {
                s.push_str(if code { "</tt>" } else { "<tt>" });
                code = !code;
                rest = r;
            } else {
                let ch = rest.chars().next().unwrap_or(' ');
                s.push(ch);
                rest = &rest[ch.len_utf8()..];
            }
        }
        if bold {
            s.push_str("</b>");
        }
        if code {
            s.push_str("</tt>");
        }
        // [text](url) -> text
        let mut t = String::new();
        let mut it = s.as_str();
        while let Some(start) = it.find('[') {
            match (it[start..].find("]("), it[start..].find(')')) {
                (Some(mid), Some(end)) if mid < end => {
                    t.push_str(&it[..start]);
                    t.push_str(&it[start + 1..start + mid]);
                    it = &it[start + end + 1..];
                }
                _ => {
                    t.push_str(&it[..=start]);
                    it = &it[start + 1..];
                }
            }
        }
        t.push_str(it);
        out.push_str(indent);
        out.push_str(&t);
        out.push('\n');
    }
    out.trim().to_string()
}

fn build() -> Window {
    let window = Window::builder().title("BG Tracker · Updates & patch notes").default_width(560).default_height(720).build();
    window.add_css_class("bgt-notes");
    let css = CssProvider::new();
    css.load_from_string(CSS);
    gtk4::style_context_add_provider_for_display(&WidgetExt::display(&window), &css, gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION + 2);
    let outer = GtkBox::new(Orientation::Vertical, 0);

    let top = GtkBox::new(Orientation::Vertical, 6);
    top.add_css_class("top");
    let state = Label::new(None);
    state.set_xalign(0.0);
    state.add_css_class("state");
    let ver = Label::new(None);
    ver.set_xalign(0.0);
    ver.add_css_class("ver");
    let status = Label::new(None);
    status.set_xalign(0.0);
    status.set_wrap(true);
    status.add_css_class("muted");
    let buttons = GtkBox::new(Orientation::Horizontal, 8);
    let restart = Button::with_label("Restart into the new version");
    restart.add_css_class("primary");
    restart.connect_clicked(|_| {
        if updater::spawn_restart() {
            crate::ui::look::run("quit");
        }
    });
    let check = Button::with_label("Check now");
    check.connect_clicked(|_| updater::check_now());
    buttons.append(&restart);
    buttons.append(&check);
    top.append(&state);
    top.append(&ver);
    top.append(&status);
    top.append(&buttons);
    outer.append(&top);

    let notes = GtkBox::new(Orientation::Vertical, 4);
    notes.add_css_class("notes");
    let scroll = ScrolledWindow::builder().hscrollbar_policy(gtk4::PolicyType::Never).vexpand(true).child(&notes).build();
    outer.append(&scroll);
    window.set_child(Some(&outer));

    let fill = {
        let notes = notes.clone();
        move || {
            while let Some(c) = notes.first_child() {
                notes.remove(&c);
            }
            let mut secs: Vec<(String, String)> = Vec::new();
            if let Some((v, body)) = updater::latest_release()
                && updater::is_newer(&v, updater::VERSION)
                && !body.trim().is_empty()
            {
                secs.push((format!("v{v} (new)"), body));
            }
            secs.extend(sections(CHANGELOG).into_iter().take(4));
            for (title, body) in secs {
                let h = Label::new(Some(&title));
                h.set_xalign(0.0);
                h.add_css_class("head");
                let b = Label::new(None);
                b.set_markup(&to_markup(&body));
                b.set_xalign(0.0);
                b.set_wrap(true);
                b.set_max_width_chars(70);
                b.add_css_class("body");
                notes.append(&h);
                notes.append(&b);
            }
        }
    };
    fill();

    let refresh = move || {
        let installed = updater::installed_version();
        match &installed {
            Some(v) => {
                state.set_text("● Update ready");
                state.add_css_class("ready");
                ver.set_text(&format!("v{v}"));
                restart.set_visible(true);
            }
            None => {
                state.set_text("You're on");
                state.remove_css_class("ready");
                ver.set_text(&format!("v{}", updater::VERSION));
                restart.set_visible(false);
            }
        }
        let s = updater::status();
        status.set_text(if s.is_empty() { "Checks on start and every 30 minutes." } else { &s });
        check.set_sensitive(!updater::checking());
    };
    refresh();
    let w = window.downgrade();
    let last = std::cell::Cell::new(String::new());
    glib::timeout_add_local(Duration::from_millis(500), move || {
        if w.upgrade().is_none() {
            return glib::ControlFlow::Break;
        }
        refresh();
        let now = updater::latest_release().map(|(v, _)| v).unwrap_or_default();
        if last.replace(now.clone()) != now {
            fill();
        }
        glib::ControlFlow::Continue
    });
    window
}

/// Opens the window (or brings it to the front).
pub fn open() {
    let existing = OPEN.with(|o| o.borrow().as_ref().and_then(glib::WeakRef::upgrade));
    let w = existing.unwrap_or_else(|| {
        let w = build();
        OPEN.with(|o| *o.borrow_mut() = Some(w.downgrade()));
        w
    });
    w.present();
    crate::ui::layer::keep_above(&w);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_split_by_version() {
        let s = sections(CHANGELOG);
        assert!(s.first().is_some_and(|(t, _)| t.starts_with('v')));
    }

    #[test]
    fn markdown_to_pango() {
        assert_eq!(to_markup("- **Bold** and `code` [link](http://x)"), "• <b>Bold</b> and <tt>code</tt> link");
        assert_eq!(to_markup("![pic](docs/a.png)\ntext & more"), "text &amp; more");
    }
}
