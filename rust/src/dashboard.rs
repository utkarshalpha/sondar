//! The dashboard: `sondar-native --dashboard`, its own small process, started from the tray. It lives only
//! while its window is open; closing it ends the process, so Windows gets every byte back.
//! Drawn by Slint's light software renderer straight into one Windows-format buffer, on a window whose
//! see-through parts show Windows' live Acrylic glass. No Windows title bar: our own minimize / maximize / close.
use std::{cell::RefCell, rc::Rc};

use slint::platform::software_renderer::{MinimalSoftwareWindow, PremultipliedRgbaColor, RepaintBufferType, TargetPixel};
use slint::platform::{Platform, PointerEventButton, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, Model, PhysicalSize, SharedString};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::MARGINS;
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{TrackMouseEvent, TRACKMOUSEEVENT, TME_LEAVE};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::history;
use crate::tray::{icon, wide};

pub const CLASS: &str = "SondarDashboard";

slint::slint! {
    export struct Item { when: string, text: string, long: bool, short: string }
    export struct MyStyle { name: string, rules: string }

    export global T {
        in-out property <bool> dark;
        out property <color> ink: dark ? #F5F7FF : #0B1533;
        out property <color> sub: dark ? #EEF2FFB3 : #0B1533A6;
        in-out property <int> glass: 2;
        // our tint over Windows' blur: Clear none, Light, Balanced, Frosted the most
        out property <color> base: glass == 0 ? transparent : glass == 1 ? (dark ? #1C203040 : #F3F6FF40) : glass == 2 ? (dark ? #1C203080 : #F3F6FF80) : (dark ? #1C2030BC : #F3F6FFBC);
        out property <color> side: dark ? #ffffff0d : #ffffff30;
        out property <color> main: dark ? #ffffff08 : #ffffff1c;
        out property <color> edge: dark ? #ffffff1a : #ffffff70;
        out property <color> card: dark ? #161C3090 : #ffffff8c;
        out property <color> navon: dark ? #ffffff1f : #ffffffb0;
        out property <color> navhover: dark ? #ffffff12 : #ffffff55;
        out property <color> chip: dark ? #ffffff10 : #0E1A3A0d;
        out property <color> chiphover: dark ? #ffffff1c : #0E1A3A1c;
        out property <color> glyph: dark ? #ffffff : #1B1B1B;
        out property <color> caphover: dark ? #ffffff14 : #00000012;
        out property <color> hero: dark ? #1D3C9CCC : #0B1A44D8;
        out property <color> barsoft: dark ? #6E95FF40 : #2F6BF045;
        out property <color> blue: #2F6BF0;
    }

    component CapBtn inherits Rectangle {
        in property <int> kind;   // 1 minimize, 2 maximize, 3 restore, 4 close
        in property <bool> hot;
        in property <bool> down;
        property <bool> close: kind == 4;
        property <color> ink: hot && close ? #ffffff : T.glyph;
        width: 46px;
        background: hot ? (close ? (down ? #A52314 : #C42B1C) : (down ? T.chiphover : T.caphover)) : transparent;
        if kind == 1: Rectangle { width: 10px; height: 1px; background: ink; }
        if kind == 2: Rectangle { width: 10px; height: 10px; border-width: 1px; border-color: ink; border-radius: 2px; }
        if kind == 3: Rectangle { width: 10px; height: 10px;
            Rectangle { x: 2px; y: 0px; width: 8px; height: 8px; border-width: 1px; border-color: ink; border-radius: 2px; }
            Rectangle { x: 0px; y: 2px; width: 8px; height: 8px; border-width: 1px; border-color: ink; border-radius: 2px; background: T.dark ? #1A2140 : #F3F6FF; } }
        if kind == 4: Text { text: "✕"; font-family: "Segoe UI Symbol"; font-size: 12px; color: ink; }
    }
    component Nav inherits Rectangle {
        in property <string> label;
        in property <bool> on;
        callback clicked;
        height: 34px;
        border-radius: 8px;
        background: on ? T.navon : (ta.has-hover ? T.navhover : transparent);
        animate background { duration: 120ms; }
        ta := TouchArea { clicked => { root.clicked(); } }
        Text { x: 12px; height: parent.height; text: label; font-size: 14px; color: T.ink; font-weight: 600; vertical-alignment: center; }
    }
    component Btn inherits Rectangle {
        in property <string> label;
        in property <bool> primary;
        callback clicked;
        width: txt.preferred-width + 20px; height: 26px; border-radius: 7px;
        background: primary ? (b.has-hover ? #2559D9 : T.blue) : (b.has-hover ? T.chiphover : T.chip);
        b := TouchArea { clicked => { root.clicked(); } }
        txt := Text { text: label; font-size: 12px; font-weight: 600; color: primary ? #ffffff : T.ink; }
    }
    component Card inherits Rectangle {
        in property <string> title;
        in property <string> action;
        callback act;
        background: T.card;
        border-radius: 12px;
        border-width: 1px; border-color: T.edge;
        VerticalLayout {
            padding: 14px; spacing: 9px; alignment: start;
            if title != "" || action != "": HorizontalLayout {
                height: 26px;
                Text { text: title; font-size: 17px; font-weight: 700; color: T.ink; vertical-alignment: center; }
                if action != "": Btn { label: action; clicked => { root.act(); } }
            }
            @children
        }
    }
    component Key inherits Rectangle {
        in property <string> t;
        width: txt.preferred-width + 20px; height: 30px; border-radius: 7px;
        background: #CBC3B4;
        Rectangle { y: 0; height: parent.height - 3px; border-radius: 7px; background: #FBF8F2; }
        txt := Text { y: 4px; text: t; font-size: 17px; font-weight: 600; color: #0E1A3A; }
    }
    component Switch inherits Rectangle {
        in property <string> label;
        in property <string> what;
        in property <bool> on;
        callback flipped(bool);
        height: max(44px, sl.preferred-height + 12px);
        sw := TouchArea { clicked => { root.flipped(!root.on); } }
        sl := VerticalLayout { x: 0; width: parent.width - 60px; alignment: center; spacing: 2px;
            Text { text: root.label; font-size: 14px; font-weight: 700; color: T.ink; }
            Text { text: root.what; font-size: 12px; color: T.sub; wrap: word-wrap; }
        }
        Rectangle { x: parent.width - 44px; width: 40px; height: 22px; border-radius: 11px;
            background: root.on ? T.blue : T.chiphover; animate background { duration: 120ms; }
            Rectangle { x: root.on ? 20px : 2px; y: 2px; width: 18px; height: 18px; border-radius: 9px; background: #ffffff;
                animate x { duration: 120ms; } }
        }
    }
    component HKey inherits Rectangle {
        in property <string> t;
        width: hk.preferred-width + 14px; height: 22px; border-radius: 6px;
        background: #ffffff24; border-width: 1px; border-color: #ffffff30;
        hk := Text { text: t; font-size: 11px; font-weight: 700; color: #ffffff; }
    }
    component KeyS inherits Rectangle {
        in property <string> t;
        width: kt.preferred-width + 14px; height: 24px; border-radius: 6px;
        background: T.chip; border-width: 1px; border-color: T.edge;
        kt := Text { text: t; font-size: 11.5px; font-weight: 700; color: T.ink; }
    }
    component Style inherits Rectangle {
        in property <string> name;
        in property <string> note;
        in property <string> tag;
        in property <bool> on;
        callback clicked;
        height: 52px; border-radius: 9px;
        background: s.has-hover ? T.chiphover : T.chip;
        border-width: on ? 2px : 0px; border-color: T.blue;
        animate background { duration: 120ms; }
        s := TouchArea { clicked => { root.clicked(); } }
        VerticalLayout {
            padding-left: 12px; padding-right: 10px; alignment: center;
            HorizontalLayout {
                Text { text: name; font-weight: 700; color: T.ink; }
                Text { text: on ? "✓" : ""; font-size: 13px; font-weight: 700; horizontal-alignment: right; vertical-alignment: center; color: T.blue; }
            }
            Text { text: note; font-size: 11px; color: T.sub; overflow: elide; }
        }
    }

    component KeyBox inherits VerticalLayout {
        in property <string> name;
        in property <string> what;
        in property <string> saved;
        in property <string> msg;
        in property <bool> ok;
        in-out property <string> draft;
        callback save();
        callback get();
        spacing: 8px;
        HorizontalLayout { spacing: 8px; height: 24px;
            Text { text: name; font-size: 14px; font-weight: 700; color: T.ink; vertical-alignment: center; }
            Text { text: saved == "" ? "Not added yet" : "Saved:  " + saved; font-size: 12.5px; color: saved == "" ? #E5484D : T.sub; vertical-alignment: center; horizontal-stretch: 1; overflow: elide; }
            VerticalLayout { alignment: center; Btn { label: "Get a free key"; clicked => { root.get(); } } }
        }
        Text { text: what; font-size: 12px; color: T.sub; wrap: word-wrap; }
        HorizontalLayout { spacing: 8px; height: 38px;
            Rectangle { border-radius: 9px; background: T.chip; border-width: ki.has-focus ? 2px : 1px; border-color: ki.has-focus ? T.blue : T.edge;
                TouchArea { clicked => { ki.focus(); } }
                ki := TextInput { x: 12px; width: parent.width - 24px; height: parent.height; vertical-alignment: center; single-line: true; input-type: password;
                    text <=> root.draft; font-size: 13.5px; color: T.ink; accepted => { root.save(); } }
                if root.draft == "": Text { x: 13px; height: parent.height; vertical-alignment: center; text: saved == "" ? "Paste your key here (Ctrl + V)" : "Paste a new key to replace it"; color: T.sub; }
            }
            Rectangle { width: 96px; border-radius: 9px; background: root.draft == "" ? T.chip : (sb.has-hover ? #2559D9 : T.blue);
                sb := TouchArea { clicked => { root.save(); } }
                Text { text: "Save"; color: root.draft == "" ? T.sub : #ffffff; font-weight: 700; } }
        }
        if msg != "": Text { text: msg; font-size: 12px; font-weight: 600; color: ok ? #2BB673 : #E5484D; wrap: word-wrap; }
    }
    component Example inherits Rectangle {
        in property <string> name;
        in property <string> keys;
        in property <string> said;
        in property <string> wrote;
        in property <bool> on;
        in property <bool> fixed;
        callback clicked;
        preferred-width: 100px; horizontal-stretch: 1; // the two cards of a row share the width evenly
        background: ta.has-hover && !fixed ? T.chiphover : T.card;
        border-radius: 12px; border-width: on ? 2px : 1px; border-color: on ? T.blue : T.edge;
        animate background { duration: 120ms; }
        ta := TouchArea { clicked => { if (!root.fixed) { root.clicked(); } } }
        VerticalLayout { padding: 16px; spacing: 7px; alignment: start;
            HorizontalLayout {
                Text { text: name; font-size: 17px; font-weight: 700; color: T.ink; }
                Text { text: fixed ? keys : (on ? "✓  In use" : "Use this"); horizontal-alignment: right; vertical-alignment: center; font-size: 12px; font-weight: 700; color: on ? T.blue : T.sub; }
            }
            Rectangle { height: 2px; }
            Text { text: "You say"; font-size: 11px; font-weight: 700; color: T.sub; }
            Text { text: "“" + said + "”"; wrap: word-wrap; font-size: 13px; color: T.sub; }
            Rectangle { height: 2px; }
            Text { text: "Sondar writes"; font-size: 11px; font-weight: 700; color: T.sub; }
            Text { text: wrote; wrap: word-wrap; font-size: 13.5px; font-weight: 600; color: T.ink; }
        }
    }

    component StyleRow inherits Rectangle {
        in property <string> name;
        in property <string> what;
        in property <string> said;
        in property <string> wrote;
        in property <bool> on;
        in property <bool> last;
        callback clicked;
        background: ta.has-hover ? T.chiphover : transparent;
        animate background { duration: 120ms; }
        ta := TouchArea { clicked => { root.clicked(); } }
        VerticalLayout { padding: 11px; padding-left: 16px; padding-right: 16px; spacing: 8px;
            HorizontalLayout { spacing: 10px;
                Rectangle { width: 18px; height: 18px; y: 1px; border-radius: 9px; border-width: 2px; border-color: on ? T.blue : T.sub; background: transparent;
                    Rectangle { width: 8px; height: 8px; border-radius: 4px; background: on ? T.blue : transparent; } }
                Text { text: name; font-size: 15px; font-weight: 700; color: T.ink; vertical-alignment: center; min-width: 64px; horizontal-stretch: 0; }
                Text { text: what; font-size: 12.5px; color: T.sub; vertical-alignment: center; horizontal-stretch: 1; overflow: elide; }
            }
            if said != "": HorizontalLayout { spacing: 10px; padding-left: 28px;
                Rectangle { horizontal-stretch: 1; preferred-width: 100px; min-width: 100px; border-radius: 9px; background: T.chip;
                    VerticalLayout { padding: 8px; padding-left: 10px; spacing: 2px;
                        Text { text: "You say"; font-size: 10.5px; font-weight: 700; color: T.sub; }
                        Text { text: "“" + said + "”"; wrap: word-wrap; font-size: 12.5px; color: T.sub; } } }
                VerticalLayout { alignment: center; Text { text: "→"; font-size: 16px; color: T.sub; } }
                Rectangle { horizontal-stretch: 1; preferred-width: 100px; min-width: 100px; border-radius: 9px; background: T.chip; border-width: 1px; border-color: on ? T.blue : T.edge;
                    VerticalLayout { padding: 8px; padding-left: 10px; spacing: 2px;
                        Text { text: "Sondar writes"; font-size: 10.5px; font-weight: 700; color: on ? T.blue : T.sub; }
                        Text { text: wrote; wrap: word-wrap; font-size: 12.5px; font-weight: 600; color: T.ink; } } }
            }
            @children
        }
        if !last: Rectangle { y: parent.height - 1px; height: 1px; background: T.edge; }
    }

    export component App inherits Window {
        in property <image> logo;
        in property <int> hover;      // 1 minimize, 2 maximize, 3 close (set by the window code)
        in property <int> pressed;
        in property <bool> is-max;
        in property <[float]> bars;
        in property <[string]> bar-labels;
        in property <[string]> days;
        in property <string> week-words;
        in property <string> saved;
        in property <string> mode;
        in property <[Item]> recent;
        in property <[Item]> history;
        in property <[Item]> setup;
        in-out property <int> page;
        callback copy(int);
        callback pick-style(string);
        in property <int> glass;
        callback set-glass(int);
        in property <bool> cleanup-on;
        in property <bool> words-on;
        in property <string> groq-left;
        in-out property <int> open-row: -1;
        in property <string> version;
        in property <string> dg-balance: "Checking...";
        callback set-flag(string, bool);
        callback open-url(string);
        in property <[string]> words;
        in-out property <string> draft;
        in property <bool> copied;
        callback add-word();
        callback remove-word(int);
        callback copy-link();
        in property <[MyStyle]> my-styles;
        in property <string> style-name;
        in property <string> style-note;
        in-out property <bool> making;
        in-out property <string> editing;
        in-out property <string> d-name;
        in-out property <string> d-rules;
        in property <string> style-error;
        callback save-style();
        callback delete-style(string);
        in property <string> ram;
        callback star();
        in property <string> dg-saved;
        in property <string> groq-saved;
        in-out property <string> dg-draft;
        in-out property <string> groq-draft;
        in property <string> dg-msg;
        in property <string> groq-msg;
        in property <bool> dg-ok;
        in property <bool> groq-ok;
        callback save-key(string);
        callback get-key(string);
        background: transparent;
        default-font-family: "Segoe UI";
        Rectangle { background: T.base; }
        VerticalLayout {
            // the title bar: part of the same glass, no separate Windows strip
            HorizontalLayout {
                height: 40px; padding-left: 16px; spacing: 9px;
                VerticalLayout { alignment: center; Image { source: root.logo; width: 20px; height: 20px; } }
                Text { text: "Sondar"; font-size: 14px; font-weight: 700; color: T.ink; vertical-alignment: center; }
                Rectangle {}
                CapBtn { kind: 1; hot: root.hover == 1; down: root.pressed == 1; }
                CapBtn { kind: root.is-max ? 3 : 2; hot: root.hover == 2; down: root.pressed == 2; }
                CapBtn { kind: 4; hot: root.hover == 3; down: root.pressed == 3; }
            }
            HorizontalLayout {
                padding: 12px; padding-top: 2px; spacing: 12px;
                Rectangle {
                    width: 168px; border-radius: 14px; background: T.side; border-width: 1px; border-color: T.edge;
                    VerticalLayout {
                        padding: 12px; spacing: 3px;
                        Nav { label: "Home"; on: root.page == 0; clicked => { root.page = 0; } }
                        Nav { label: "History"; on: root.page == 1; clicked => { root.page = 1; } }
                        Nav { label: "Styles"; on: root.page == 2; clicked => { root.page = 2; } }
                        Nav { label: "Dictionary"; on: root.page == 3; clicked => { root.page = 3; } }
                        Nav { label: "Usage"; on: root.page == 5; clicked => { root.page = 5; } }
                        Nav { label: "Settings"; on: root.page == 4; clicked => { root.page = 4; } }
                        Rectangle {}
                        Nav { label: "★  Star on GitHub"; on: false; clicked => { root.star(); } }
                        HorizontalLayout { padding-left: 15px; Text { text: "Sondar " + root.version; font-size: 11px; color: T.sub; } }
                    }
                }
                Rectangle {
                    border-radius: 14px; background: T.main; border-width: 1px; border-color: T.edge;
                    // Home: scrolls when the window is small, nothing is cut off
                    if root.page == 0: hf := Flickable {
                        content-height: hv.preferred-height;
                        hv := VerticalLayout {
                            width: hf.width; padding: 14px; spacing: 12px; alignment: start;
                            Rectangle {
                                border-radius: 14px; background: T.hero;
                                VerticalLayout {
                                    padding: 20px; padding-bottom: 18px; spacing: 6px;
                                    HorizontalLayout { spacing: 8px; height: 34px;
                                        Text { text: "Press"; font-size: 24px; font-weight: 700; color: white; vertical-alignment: center; }
                                        VerticalLayout { alignment: center; Key { t: "Ctrl"; } }
                                        VerticalLayout { alignment: center; Key { t: "Win"; } }
                                        Text { text: "and talk."; font-size: 24px; font-weight: 700; color: white; vertical-alignment: center; }
                                        Rectangle { horizontal-stretch: 1; }
                                        if root.ram != "": VerticalLayout { alignment: center;
                                            Rectangle { height: 26px; width: rt.preferred-width + 34px; border-radius: 13px; background: #ffffff1c;
                                                Rectangle { x: 12px; width: 7px; height: 7px; border-radius: 3.5px; background: #45D483; }
                                                rt := Text { x: 25px; text: "Running · " + root.ram; font-size: 11.5px; font-weight: 600; color: #ffffffd8; } } }
                                    }
                                    Text { text: "Press them again and Sondar pastes it, cleaned up, wherever your cursor is. You can also click the small bar at the bottom of your screen."; font-size: 13px; color: #ffffffcc; wrap: word-wrap; }
                                    Rectangle { height: 8px; }
                                    HorizontalLayout { spacing: 22px; alignment: start; height: 22px;
                                        HorizontalLayout { spacing: 4px; HKey { t: "Ctrl"; } HKey { t: "Win"; }
                                            Text { text: "  Clean"; font-size: 12.5px; font-weight: 600; color: #ffffffe0; vertical-alignment: center; } }
                                        HorizontalLayout { spacing: 4px; HKey { t: "Ctrl"; } HKey { t: "Shift"; } HKey { t: "Win"; }
                                            Text { text: "  " + root.style-name; font-size: 12.5px; font-weight: 600; color: #ffffffe0; vertical-alignment: center; } }
                                        HorizontalLayout { spacing: 4px; HKey { t: "Esc"; }
                                            Text { text: "  Cancel"; font-size: 12.5px; font-weight: 600; color: #ffffffe0; vertical-alignment: center; } }
                                    }
                                }
                            }
                            HorizontalLayout {
                                spacing: 12px;
                                Card {
                                    title: "This week"; horizontal-stretch: 3; preferred-width: 100px;
                                    HorizontalLayout { spacing: 6px; alignment: start;
                                        Text { text: root.week-words; font-size: 22px; font-weight: 700; color: T.ink; vertical-alignment: bottom; }
                                        Text { text: "words"; font-size: 13px; color: T.sub; vertical-alignment: bottom; }
                                        Text { text: "   " + root.saved + " of typing saved"; font-size: 12px; color: T.sub; vertical-alignment: bottom; overflow: elide; }
                                    }
                                    HorizontalLayout {
                                        spacing: 6px; height: 104px;
                                        for h[i] in root.bars: VerticalLayout {
                                            alignment: end; spacing: 4px;
                                            Text { text: root.bar-labels[i]; font-size: 10.5px; font-weight: 600; horizontal-alignment: center; color: i == root.bars.length - 1 ? T.ink : T.sub; }
                                            Rectangle { height: max(3px, 64px * h); border-radius: 4px; background: i == root.bars.length - 1 ? T.blue : T.barsoft; }
                                            Text { text: root.days[i]; font-size: 10.5px; horizontal-alignment: center; color: i == root.bars.length - 1 ? T.ink : T.sub; font-weight: i == root.bars.length - 1 ? 700 : 400; }
                                        }
                                    }
                                }
                                Card {
                                    title: "Writing style"; horizontal-stretch: 2; preferred-width: 100px;
                                    Text { text: "Ctrl + Shift + Win writes in"; font-size: 12px; color: T.sub; }
                                    Text { text: root.style-name; font-size: 22px; font-weight: 700; color: T.blue; overflow: elide; }
                                    Text { text: root.style-note; font-size: 12.5px; color: T.sub; wrap: word-wrap; height: 52px; }
                                    HorizontalLayout { alignment: start; Btn { label: "Change style"; clicked => { root.page = 2; } } }
                                }
                            }
                            Card {
                                title: "Recent"; action: "All history"; act => { root.page = 1; }
                                if root.recent.length == 0: Text { text: "Nothing yet. Press Ctrl + Win anywhere and talk."; color: T.sub; }
                                for r in root.recent: HorizontalLayout { spacing: 12px; height: 24px;
                                    Text { text: r.when; width: 92px; color: T.sub; font-size: 12px; vertical-alignment: center; }
                                    Text { text: r.text; font-size: 13.5px; color: T.ink; overflow: elide; vertical-alignment: center; horizontal-stretch: 1; }
                                }
                            }
                        }
                    }
                    // History
                    if root.page == 1: VerticalLayout {
                        padding: 14px; spacing: 10px;
                        Text { text: "History"; font-size: 24px; font-weight: 700; color: T.ink; }
                        Text { text: "Kept on this PC only."; color: T.sub; }
                        f := Flickable {
                            content-height: col.preferred-height;
                            col := VerticalLayout {
                                width: f.width - 4px; spacing: 0px; alignment: start;
                                if root.history.length == 0: Text { text: "Nothing yet. Press Ctrl + Win anywhere and talk."; color: T.sub; }
                                for h[i] in root.history: VerticalLayout {
                                    if i > 0: Rectangle { height: 1px; background: T.edge; }
                                    HorizontalLayout { padding-top: 10px; padding-bottom: 10px; padding-right: 4px; spacing: 12px;
                                        Text { text: h.when; width: 96px; color: T.sub; font-size: 12px; font-weight: 600; }
                                        VerticalLayout { spacing: 4px; horizontal-stretch: 1;
                                            Text {
                                                text: i == root.open-row ? h.text : h.short; font-size: 13.5px; color: T.ink; wrap: word-wrap;
                                                TouchArea { mouse-cursor: pointer; clicked => { root.open-row = i == root.open-row ? -1 : i; } }
                                            }
                                            if h.long: Text {
                                                text: i == root.open-row ? "Show less" : "Show all";
                                                font-size: 12px; font-weight: 600; color: T.blue;
                                                TouchArea { mouse-cursor: pointer; clicked => { root.open-row = i == root.open-row ? -1 : i; } }
                                            }
                                        }
                                        VerticalLayout { alignment: start; Btn { label: "Copy"; clicked => { root.copy(i); } } }
                                    }
                                }
                            }
                        }
                    }
                    // Usage
                    if root.page == 5: VerticalLayout {
                        padding: 14px; spacing: 12px; alignment: start;
                        Text { text: "Usage"; font-size: 24px; font-weight: 700; color: T.ink; }
                        Card {
                            title: "This week and today";
                            HorizontalLayout { spacing: 10px; height: 24px;
                                Text { text: "This week"; width: 120px; color: T.sub; font-size: 12px; vertical-alignment: center; }
                                Text { text: root.week-words + " words, " + root.saved + " of typing saved"; font-size: 13.5px; font-weight: 600; color: T.ink; vertical-alignment: center; }
                            }
                            HorizontalLayout { spacing: 10px; height: 24px;
                                Text { text: "Groq today"; width: 120px; color: T.sub; font-size: 12px; vertical-alignment: center; }
                                Text { text: root.groq-left; font-size: 13.5px; font-weight: 600; color: T.ink; vertical-alignment: center; horizontal-stretch: 1; overflow: elide; }
                            }
                            HorizontalLayout { spacing: 10px; height: 28px;
                                Text { text: "Deepgram credit"; width: 120px; color: T.sub; font-size: 12px; vertical-alignment: center; }
                                Text { text: root.dg-balance; font-size: 13.5px; font-weight: 600; color: T.ink; vertical-alignment: center; horizontal-stretch: 1; }
                                VerticalLayout { alignment: center; Btn { label: "Open"; clicked => { root.open-url("https://console.deepgram.com/"); } } }
                            }
                        }
                    }
                    // Settings
                    if root.page == 4: sf := Flickable {
                        content-height: sv.preferred-height;
                        sv := VerticalLayout { width: sf.width;
                        padding: 14px; spacing: 12px; alignment: start;
                        Text { text: "Settings"; font-size: 24px; font-weight: 700; color: T.ink; }
                        Card {
                            title: "Keys";
                            Text { text: "Sondar uses your own keys. They are saved only on this PC."; color: T.sub; font-size: 12.5px; wrap: word-wrap; }
                            KeyBox { name: "Deepgram"; what: "Turns your voice into text. A new account gets free credit, enough for many hours of talking.";
                                saved: root.dg-saved; msg: root.dg-msg; ok: root.dg-ok; draft <=> root.dg-draft;
                                save => { root.save-key("deepgram"); } get => { root.get-key("deepgram"); } }
                            Rectangle { height: 1px; background: T.edge; }
                            KeyBox { name: "Groq"; what: "Cleans up what you say and writes every style. Free to get, and needed for Sondar to work well.";
                                saved: root.groq-saved; msg: root.groq-msg; ok: root.groq-ok; draft <=> root.groq-draft;
                                save => { root.save-key("groq"); } get => { root.get-key("groq"); } }
                        }
                        Card {
                            title: "How Sondar behaves";
                            Switch { label: "Clean up what I say"; what: "Ctrl + Win removes fillers and fixes mistakes. Off: your words go out exactly as heard. Styles always clean up.";
                                on: root.cleanup-on; flipped(v) => { root.set-flag("cleanup", v); } }
                            Switch { label: "Show words in the pill"; what: "Your words appear in the pill as you speak. Off: only the moving bars.";
                                on: root.words-on; flipped(v) => { root.set-flag("pill_words", v); } }
                        }
                        Card {
                            title: "Look";
                            Text { text: "How much of what is behind Sondar shows through"; color: T.sub; font-size: 12.5px; }
                            HorizontalLayout { spacing: 8px; alignment: start;
                                for g[i] in ["Clear", "Light", "Balanced", "Frosted"]: Rectangle {
                                    width: 104px; height: 36px; border-radius: 9px;
                                    background: root.glass == i ? T.blue : (ga.has-hover ? T.chiphover : T.chip);
                                    ga := TouchArea { clicked => { root.set-glass(i); } }
                                    Text { text: g; font-weight: 700; color: root.glass == i ? #ffffff : T.ink; }
                                }
                            }
                            Text { text: "Light or dark follows Windows."; color: T.sub; font-size: 11.5px; }
                        }
                        Card {
                            title: "Setup";
                            for s in root.setup: HorizontalLayout { spacing: 10px; height: 24px;
                                Text { text: s.when; width: 120px; color: T.sub; font-size: 12px; vertical-alignment: center; }
                                Text { text: s.text; font-size: 13.5px; font-weight: 600; color: T.ink; vertical-alignment: center; }
                            }
                        }
                        Card {
                            title: "About";
                            HorizontalLayout { spacing: 10px; height: 30px;
                                VerticalLayout { alignment: center; horizontal-stretch: 1;
                                    Text { text: "Sondar " + root.version; font-size: 14px; font-weight: 700; color: T.ink; }
                                    Text { text: "Free and open source, MIT licence"; font-size: 12px; color: T.sub; } }
                            }
                            Rectangle { height: 1px; background: T.edge; }
                            HorizontalLayout { spacing: 10px; height: 30px;
                                Text { text: "Made by Utkarsh Tiwari"; color: T.ink; vertical-alignment: center; horizontal-stretch: 1; }
                                VerticalLayout { alignment: center; Btn { label: "GitHub"; clicked => { root.open-url("https://github.com/utkarshalpha"); } } }
                            }
                            HorizontalLayout { spacing: 10px; height: 30px;
                                Text { text: "Something not working?"; color: T.ink; vertical-alignment: center; horizontal-stretch: 1; }
                                VerticalLayout { alignment: center; Btn { label: "Report it"; clicked => { root.open-url("https://github.com/utkarshalpha/sondar/issues"); } } }
                            }
                            HorizontalLayout { spacing: 10px; height: 30px;
                                Text { text: "Share Sondar with a friend"; color: T.ink; vertical-alignment: center; horizontal-stretch: 1; }
                                VerticalLayout { alignment: center; Btn { label: root.copied ? "Copied" : "Copy link"; clicked => { root.copy-link(); } } }
                            }
                        }
                    }
                    }
                    // Styles
                    if root.page == 2: stf := Flickable {
                        content-height: stv.preferred-height;
                        stv := VerticalLayout { width: stf.width;
                        padding: 14px; spacing: 12px; alignment: start;
                        Text { text: "Styles"; font-size: 24px; font-weight: 700; color: T.ink; }
                        Text { text: "Ctrl + Win cleans up what you say, in the language you spoke. Ctrl + Shift + Win also writes it in the style you pick."; color: T.sub; }
                        Rectangle { border-radius: 12px; background: T.card; border-width: 1px; border-color: T.edge; clip: true;
                            VerticalLayout {
                                StyleRow { name: "Formal"; on: root.mode == "formal"; clicked => { root.pick-style("formal"); }
                                    what: "For work. Calm, clear English, even when you are angry or speak Hindi.";
                                    said: "yaar report abhi tak nahi aayi, teen baar bola, kal subah tak chahiye";
                                    wrote: "I haven't received the report yet. I've asked three times now, so could you please send it by tomorrow morning?"; }
                                StyleRow { name: "Prompt"; on: root.mode == "prompt"; clicked => { root.pick-style("prompt"); }
                                    what: "For AI agents. A clear task they get right the first time.";
                                    said: "login pe error aa raha hai, shayad token expire ho raha hai, abhi code mat badlo";
                                    wrote: "Signing in shows an error. I suspect the token is expiring. Investigate and tell me what you find, and don't change any code yet."; }
                                StyleRow { name: "Gen Z"; on: root.mode == "genz"; clicked => { root.pick-style("genz"); }
                                    what: "For friends. Lowercase, short forms, the right emoji.";
                                    said: "hey are you coming to the gym tomorrow at 7, let me know";
                                    wrote: "u coming to the gym tmrw at 7? lmk 💪"; }
                                for st in root.my-styles: StyleRow { name: st.name; what: st.rules; on: root.mode == "u:" + st.name; clicked => { root.pick-style("u:" + st.name); }
                                    HorizontalLayout { padding-left: 28px; spacing: 6px; alignment: start;
                                        Btn { label: "Edit"; clicked => { root.d-name = st.name; root.d-rules = st.rules; root.editing = st.name; root.making = true; } }
                                        Btn { label: "Delete"; clicked => { root.delete-style(st.name); } }
                                    }
                                }
                                if !root.making: Rectangle { height: 50px; background: mk.has-hover ? T.chiphover : transparent;
                                    mk := TouchArea { clicked => { root.d-name = ""; root.d-rules = ""; root.editing = ""; root.making = true; } }
                                    HorizontalLayout { padding-left: 16px; spacing: 10px; alignment: start;
                                        Text { text: "+"; width: 18px; horizontal-alignment: center; font-size: 19px; font-weight: 700; color: T.blue; vertical-alignment: center; }
                                        Text { text: "Create your own style"; font-size: 14px; font-weight: 700; color: T.blue; vertical-alignment: center; }
                                        Text { text: "Give it a name and say how it should sound."; font-size: 12.5px; color: T.sub; vertical-alignment: center; }
                                    }
                                }
                                if root.making: VerticalLayout { padding: 14px; padding-left: 16px; padding-right: 16px; spacing: 8px;
                                    Text { text: root.editing == "" ? "New style" : "Edit " + root.editing; font-size: 15px; font-weight: 700; color: T.ink; }
                                    Rectangle { height: 36px; border-radius: 9px; background: T.chip; border-width: nm.has-focus ? 2px : 1px; border-color: nm.has-focus ? T.blue : T.edge;
                                        TouchArea { clicked => { nm.focus(); } }
                                        nm := TextInput { x: 12px; width: parent.width - 24px; height: parent.height; vertical-alignment: center; single-line: true; text <=> root.d-name; font-size: 13px; color: T.ink; }
                                        if root.d-name == "": Text { x: 13px; width: parent.width - 26px; height: parent.height; vertical-alignment: center; overflow: elide; text: "Name, like LinkedIn or Client email"; color: T.sub; font-size: 13px; }
                                    }
                                    Rectangle { height: 76px; border-radius: 9px; background: T.chip; border-width: ru.has-focus ? 2px : 1px; border-color: ru.has-focus ? T.blue : T.edge;
                                        TouchArea { clicked => { ru.focus(); } }
                                        ru := TextInput { x: 12px; y: 9px; width: parent.width - 24px; height: parent.height - 18px; single-line: false; wrap: word-wrap; text <=> root.d-rules; font-size: 13px; color: T.ink; }
                                        if root.d-rules == "": Text { x: 13px; y: 9px; width: parent.width - 26px; wrap: word-wrap; text: "How it should sound. Like: short, friendly LinkedIn posts, no emojis, end with a question."; color: T.sub; font-size: 13px; }
                                    }
                                    HorizontalLayout { spacing: 8px;
                                        Text { text: root.style-error; font-size: 12px; color: #E5484D; vertical-alignment: center; horizontal-stretch: 1; }
                                        Btn { label: "Cancel"; clicked => { root.making = false; } }
                                        Btn { label: "Save style"; primary: true; clicked => { root.save-style(); } }
                                    }
                                }
                            }
                        }
                    }
                    }
                    // Dictionary
                    if root.page == 3: VerticalLayout {
                        padding: 14px; spacing: 12px; alignment: start;
                        Text { text: "Dictionary"; font-size: 24px; font-weight: 700; color: T.ink; }
                        Text { text: "Words Sondar gets wrong, like names. Add them once and they are spelled right every time."; color: T.sub; }
                        Card {
                            HorizontalLayout { spacing: 8px; height: 40px;
                                Rectangle { border-radius: 9px; background: T.chip; border-width: inp.has-focus ? 2px : 1px; border-color: inp.has-focus ? T.blue : T.edge;
                                    TouchArea { clicked => { inp.focus(); } }
                                    inp := TextInput { x: 12px; width: parent.width - 24px; height: parent.height; vertical-alignment: center; single-line: true;
                                        text <=> root.draft; font-size: 14px; color: T.ink; accepted => { root.add-word(); } }
                                    if root.draft == "": Text { x: 13px; height: parent.height; vertical-alignment: center; text: "Add a name, brand or product"; color: T.sub; }
                                }
                                Rectangle { width: 96px; border-radius: 9px; background: root.draft == "" ? T.chip : (ab.has-hover ? #2559D9 : T.blue);
                                    ab := TouchArea { clicked => { root.add-word(); } }
                                    Text { text: "Add"; color: root.draft == "" ? T.sub : #ffffff; font-weight: 700; } }
                            }
                        }
                        Card {
                            title: "Your words";
                            if root.words.length == 0: Text { text: "No words yet. Add the ones Sondar gets wrong."; color: T.sub; }
                            for w[i] in root.words: HorizontalLayout { spacing: 10px; height: 30px;
                                Text { text: w; font-size: 14px; font-weight: 600; color: T.ink; vertical-alignment: center; }
                                VerticalLayout { alignment: center; Btn { label: "Remove"; clicked => { root.remove-word(i); } } }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// One pixel in Windows' own order (blue, green, red, alpha, premultiplied), so the renderer draws straight
/// into the buffer Windows shows: one copy of the window in memory instead of two.
#[repr(transparent)]
#[derive(Clone, Copy, Default)]
struct Bgra(u32);
impl TargetPixel for Bgra {
    fn blend(&mut self, c: PremultipliedRgbaColor) {
        let a = 255 - c.alpha as u32;
        let p = self.0;
        let ch = |sh: u32, v: u8| ((((p >> sh) & 0xff) * a / 255 + v as u32).min(255)) << sh;
        self.0 = ch(24, c.alpha) | ch(16, c.red) | ch(8, c.green) | ch(0, c.blue);
    }
    fn from_rgb(r: u8, g: u8, b: u8) -> Self {
        Bgra(0xff00_0000 | (r as u32) << 16 | (g as u32) << 8 | b as u32)
    }
    fn background() -> Self {
        Bgra(0)
    }
}

struct Plat(Rc<MinimalSoftwareWindow>);
impl Platform for Plat {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.0.clone())
    }
}

struct State {
    win: Rc<MinimalSoftwareWindow>,
    app: App,
    buf: Vec<Bgra>,
    w: u32,
    h: u32,
    scale: f32,
    hover: i32,
    pressed: i32,
}
thread_local!(static ST: RefCell<Option<State>> = const { RefCell::new(None) });

const BAR: f32 = 40.0; // title bar height, logical px (matches the layout above)
const BTN: f32 = 46.0; // caption button width
const WM_MOUSELEAVE: u32 = 0x02A3;
const WM_NCMOUSELEAVE: u32 = 0x02A2;
const TME_NONCLIENT: u32 = 0x10;

fn lo(l: LPARAM) -> i32 { (l & 0xffff) as i16 as i32 }
fn hi(l: LPARAM) -> i32 { ((l >> 16) & 0xffff) as i16 as i32 }
fn btn_of(ht: usize) -> i32 { match ht as u32 { HTMINBUTTON => 1, HTMAXBUTTON => 2, HTCLOSE => 3, _ => 0 } }
fn redraw(hwnd: HWND) { unsafe { InvalidateRect(hwnd, std::ptr::null(), 0); } }

fn set_hover(hwnd: HWND, h: i32) {
    ST.with(|s| if let Some(s) = s.borrow_mut().as_mut() {
        if s.hover != h { s.hover = h; s.app.set_hover(h); redraw(hwnd); }
    });
}
fn set_pressed(hwnd: HWND, p: i32) {
    ST.with(|s| if let Some(s) = s.borrow_mut().as_mut() { s.pressed = p; s.app.set_pressed(p); });
    redraw(hwnd);
}
fn pointer(hwnd: HWND, ev: impl FnOnce(LogicalPosition) -> WindowEvent, x: i32, y: i32) {
    ST.with(|s| if let Some(s) = s.borrow().as_ref() {
        s.win.window().dispatch_event(ev(LogicalPosition::new(x as f32 / s.scale, y as f32 / s.scale)));
    });
    redraw(hwnd);
}

/// Windows dark or light, as set in Settings > Personalization > Colors (apps).
pub(crate) fn system_dark() -> bool {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    let key = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
    let val = wide("AppsUseLightTheme");
    let (mut v, mut n) = (1u32, 4u32);
    unsafe { RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), val.as_ptr(), RRF_RT_REG_DWORD, std::ptr::null_mut(), &mut v as *mut _ as _, &mut n) };
    v == 0
}
fn apply_theme(hwnd: HWND) {
    let dark = system_dark();
    ST.with(|s| if let Some(s) = s.borrow().as_ref() { let t = s.app.global::<T>(); t.set_dark(dark); t.set_glass(glass_level()); });
    let d: BOOL = dark as BOOL;
    unsafe {
        DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE as u32, &d as *const _ as _, 4);
        set_glass(hwnd);
    }
    redraw(hwnd);
}

unsafe fn hit_test(hwnd: HWND, lp: LPARAM) -> u32 {
    let scale = ST.with(|s| s.borrow().as_ref().map(|s| s.scale).unwrap_or(1.0));
    let mut p = POINT { x: lo(lp), y: hi(lp) };
    ScreenToClient(hwnd, &mut p);
    let mut r: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut r);
    let (w, h) = (r.right, r.bottom);
    if IsZoomed(hwnd) == 0 {
        let e = (6.0 * scale) as i32;
        let (l, rt, t, b) = (p.x < e, p.x >= w - e, p.y < e, p.y >= h - e);
        match (t, b, l, rt) {
            (true, _, true, _) => return HTTOPLEFT,
            (true, _, _, true) => return HTTOPRIGHT,
            (_, true, true, _) => return HTBOTTOMLEFT,
            (_, true, _, true) => return HTBOTTOMRIGHT,
            (true, ..) => return HTTOP,
            (_, true, ..) => return HTBOTTOM,
            (_, _, true, _) => return HTLEFT,
            (_, _, _, true) => return HTRIGHT,
            _ => {}
        }
    }
    if p.y < (BAR * scale) as i32 {
        let bw = (BTN * scale) as i32;
        if p.x >= w - bw { HTCLOSE } else if p.x >= w - 2 * bw { HTMAXBUTTON } else if p.x >= w - 3 * bw { HTMINBUTTON } else { HTCAPTION }
    } else {
        HTCLIENT
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        // no Windows title bar or border: the whole window is ours to draw
        WM_GETMINMAXINFO => {
            let sc = ST.with(|s| s.borrow().as_ref().map(|s| s.scale).unwrap_or(1.0));
            let mm = &mut *(lp as *mut MINMAXINFO);
            mm.ptMinTrackSize = POINT { x: (880.0 * sc) as i32, y: (600.0 * sc) as i32 };
            0
        }
        WM_NCCALCSIZE if wp != 0 => {
            if IsZoomed(hwnd) != 0 {
                let p = &mut *(lp as *mut NCCALCSIZE_PARAMS);
                let dpi = GetDpiForWindow(hwnd);
                let pad = GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
                let fx = GetSystemMetricsForDpi(SM_CXFRAME, dpi) + pad;
                let fy = GetSystemMetricsForDpi(SM_CYFRAME, dpi) + pad;
                p.rgrc[0].left += fx; p.rgrc[0].right -= fx; p.rgrc[0].top += fy; p.rgrc[0].bottom -= fy;
            }
            0
        }
        WM_NCHITTEST => hit_test(hwnd, lp) as LRESULT,
        WM_ERASEBKGND => 1,
        // always "active" to Windows: the blur never turns into flat grey when you click elsewhere
        WM_NCACTIVATE => DefWindowProcW(hwnd, msg, 1, -1),
        WM_SETTINGCHANGE => { apply_theme(hwnd); DefWindowProcW(hwnd, msg, wp, lp) }
        WM_SIZE => {
            let (w, h) = ((lp & 0xffff) as u32, ((lp >> 16) & 0xffff) as u32);
            let zoomed = IsZoomed(hwnd) != 0;
            ST.with(|s| if let Some(s) = s.borrow_mut().as_mut() {
                s.app.set_is_max(zoomed);
                if w > 0 && h > 0 && (w, h) != (s.w, s.h) {
                    s.w = w; s.h = h;
                    s.buf = vec![Bgra(0); (w * h) as usize];
                    s.buf.shrink_to_fit();
                    s.win.window().set_size(PhysicalSize::new(w, h));
                    s.win.request_redraw();
                }
            });
            redraw(hwnd);
            0
        }
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            ST.with(|s| if let Some(s) = s.borrow_mut().as_mut() {
                slint::platform::update_timers_and_animations();
                let (w, buf) = (s.w as usize, &mut s.buf);
                s.win.draw_if_needed(|r| { buf.fill(Bgra(0)); r.render(buf.as_mut_slice(), w); });
                let mut bmi: BITMAPINFO = std::mem::zeroed();
                bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
                bmi.bmiHeader.biWidth = s.w as i32;
                bmi.bmiHeader.biHeight = -(s.h as i32);
                bmi.bmiHeader.biPlanes = 1;
                bmi.bmiHeader.biBitCount = 32;
                SetDIBitsToDevice(hdc, 0, 0, s.w, s.h, 0, 0, 0, s.h, s.buf.as_ptr() as _, &bmi, DIB_RGB_COLORS);
                if s.win.has_active_animations() { InvalidateRect(hwnd, std::ptr::null(), 0); }
            });
            EndPaint(hwnd, &ps);
            0
        }
        // our own minimize / maximize / close: Windows says the mouse is over them; we draw and act
        WM_NCMOUSEMOVE => {
            set_hover(hwnd, btn_of(wp));
            ST.with(|s| if let Some(s) = s.borrow().as_ref() { s.win.window().dispatch_event(WindowEvent::PointerExited); });
            let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE | TME_NONCLIENT, hwndTrack: hwnd, dwHoverTime: 0 };
            TrackMouseEvent(&mut tme);
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_NCMOUSELEAVE => { set_hover(hwnd, 0); set_pressed(hwnd, 0); 0 }
        WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK if btn_of(wp) != 0 => { set_pressed(hwnd, btn_of(wp)); 0 }
        WM_NCLBUTTONUP if btn_of(wp) != 0 => {
            let was = ST.with(|s| s.borrow().as_ref().map(|s| s.pressed).unwrap_or(0));
            set_pressed(hwnd, 0);
            if was == btn_of(wp) {
                match was {
                    1 => { ShowWindow(hwnd, SW_MINIMIZE); }
                    2 => { ShowWindow(hwnd, if IsZoomed(hwnd) != 0 { SW_RESTORE } else { SW_MAXIMIZE }); }
                    _ => { PostMessageW(hwnd, WM_CLOSE, 0, 0); }
                }
            }
            0
        }
        WM_MOUSEMOVE => {
            set_hover(hwnd, 0);
            pointer(hwnd, |p| WindowEvent::PointerMoved { position: p }, lo(lp), hi(lp));
            let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
            TrackMouseEvent(&mut tme);
            0
        }
        WM_LBUTTONDOWN => { pointer(hwnd, |p| WindowEvent::PointerPressed { position: p, button: PointerEventButton::Left }, lo(lp), hi(lp)); 0 }
        WM_LBUTTONUP => { pointer(hwnd, |p| WindowEvent::PointerReleased { position: p, button: PointerEventButton::Left }, lo(lp), hi(lp)); 0 }
        WM_MOUSEWHEEL => {
            let mut p = POINT { x: lo(lp), y: hi(lp) };
            ScreenToClient(hwnd, &mut p);
            let dy = ((wp >> 16) & 0xffff) as i16 as f32 / 120.0 * 60.0;
            pointer(hwnd, |pos| WindowEvent::PointerScrolled { position: pos, delta_x: 0.0, delta_y: dy }, p.x, p.y);
            0
        }
        WM_MOUSELEAVE => {
            ST.with(|s| if let Some(s) = s.borrow().as_ref() { s.win.window().dispatch_event(WindowEvent::PointerExited); });
            redraw(hwnd);
            0
        }
        WM_KEYDOWN if wp == 0x1B => { PostMessageW(hwnd, WM_CLOSE, 0, 0); 0 } // Esc closes
        WM_KEYDOWN if matches!(wp, 0x23 | 0x24 | 0x25 | 0x27 | 0x2E) => {
            use slint::platform::Key;
            let k = match wp { 0x23 => Key::End, 0x24 => Key::Home, 0x25 => Key::LeftArrow, 0x27 => Key::RightArrow, _ => Key::Delete };
            send_key(hwnd, k.into());
            0
        }
        WM_CHAR => {
            use slint::platform::Key;
            match wp as u32 {
                8 => send_key(hwnd, Key::Backspace.into()),
                13 => send_key(hwnd, Key::Return.into()),
                0x16 => {
                    // Ctrl+V: the clipboard's text, on one line
                    if let Some(v) = crate::paste::get_text() {
                        let t = String::from_utf16_lossy(&v[..v.len().saturating_sub(1)]).replace(['\r', '\n'], " ");
                        send_key(hwnd, t.into());
                    }
                }
                c if c >= 32 => if let Some(ch) = char::from_u32(c) { send_key(hwnd, ch.to_string().into()); },
                _ => {}
            }
            0
        }
        WM_TIMER => { DestroyWindow(hwnd); 0 }
        WM_DESTROY => { PostQuitMessage(0); 0 }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

fn send_key(hwnd: HWND, t: SharedString) {
    ST.with(|s| if let Some(s) = s.borrow().as_ref() {
        s.win.window().dispatch_event(WindowEvent::KeyPressed { text: t.clone() });
        s.win.window().dispatch_event(WindowEvent::KeyReleased { text: t });
    });
    redraw(hwnd);
}

/// The first lines of a long dictation, cut after a whole word.
fn short(t: &str) -> String {
    if t.chars().count() <= 230 { return t.to_string(); }
    let head: String = t.chars().take(220).collect();
    let cut = head.rfind(' ').unwrap_or(head.len());
    format!("{}…", head[..cut].trim_end_matches([',', '.', ' ']))
}

fn word_model(w: Vec<String>) -> slint::ModelRc<SharedString> {
    slint::ModelRc::new(slint::VecModel::from(w.into_iter().map(SharedString::from).collect::<Vec<_>>()))
}

static HWND_MAIN: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

fn glass_level() -> i32 {
    crate::util::load_json("settings.json")["glass"].as_i64().unwrap_or(2).clamp(0, 3) as i32
}

/// Windows 11's own Acrylic blurs whatever is behind the window (any app). It stays while Sondar is not
/// focused because the window always reports itself active (WM_NCACTIVATE). How strong the glass looks is
/// our tint on top (T.glass): Clear, Light, Balanced or Frosted. (The older accent trick draws plain black
/// on new Windows builds, so it is not used.)
unsafe fn set_glass(hwnd: HWND) {
    let backdrop: i32 = 3;
    DwmSetWindowAttribute(hwnd, DWMWA_SYSTEMBACKDROP_TYPE as u32, &backdrop as *const _ as _, 4);
}

fn items(v: Vec<(String, String)>) -> slint::ModelRc<Item> {
    slint::ModelRc::new(slint::VecModel::from(v.into_iter().map(|(w, t)| Item { long: t.chars().count() > 230, short: short(&t).into(), when: w.into(), text: t.into() }).collect::<Vec<_>>()))
}

fn num(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 { out.push(','); }
        out.push(c);
    }
    out
}

/// Fills the dashboard from the history file and settings: everything shown is real.
/// Today's free Groq uses, from the last answer Groq gave (no extra request).
fn groq_left() -> String {
    let u = crate::util::load_json("groq-usage.json");
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let at = u["at"].as_u64().unwrap_or(0);
    let (left, limit) = (u["left"].as_i64().unwrap_or(-1), u["limit"].as_i64().unwrap_or(-1));
    if at == 0 || now.saturating_sub(at) > 86_400 || left < 0 || limit <= 0 {
        return "Not used yet today".into();
    }
    let main = u["model"].as_str().unwrap_or("").contains("120b");
    format!("{left} of {limit} free clean-ups left{}", if main { "" } else { " on the backup model" })
}

/// The styles on both pages: the one in use, its line, and the user's own.
fn show_styles(app: &App) {
    let mode = crate::styles::current();
    app.set_style_name(crate::styles::label(&mode).into());
    app.set_style_note(crate::styles::note(&mode).into());
    app.set_mode(mode.into());
    let mine: Vec<MyStyle> = crate::styles::mine().into_iter().map(|(n, r)| MyStyle { name: n.into(), rules: r.into() }).collect();
    app.set_my_styles(std::rc::Rc::new(slint::VecModel::from(mine)).into());
}

fn fill(app: &App) {
    let all = history::load();
    let (y, m, d, ..) = history::now();
    let today = history::days(y, m, d);
    let words = |t: &str| t.split_whitespace().count();
    let mut per = [0usize; 7];
    for e in &all {
        let back = today - e.day;
        if (0..7).contains(&back) { per[6 - back as usize] += words(&e.text); }
    }
    let top = *per.iter().max().unwrap_or(&0) as f32;
    app.set_bars(slint::ModelRc::new(slint::VecModel::from(per.iter().map(|&w| if top > 0.0 { w as f32 / top } else { 0.0 }).collect::<Vec<_>>())));
    const WD: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"]; // 1970-01-01 was a Thursday
    app.set_days(slint::ModelRc::new(slint::VecModel::from(
        (0..7).map(|i| SharedString::from(if i == 6 { "Today" } else { WD[(today - 6 + i).rem_euclid(7) as usize] })).collect::<Vec<_>>())));
    let week: usize = per.iter().sum();
    let short = |w: usize| if w == 0 { String::new() } else if w < 1000 { w.to_string() } else { format!("{:.1}k", w as f32 / 1000.0) };
    app.set_bar_labels(slint::ModelRc::new(slint::VecModel::from(per.iter().map(|&w| SharedString::from(short(w))).collect::<Vec<_>>())));
    app.set_week_words(num(week).into());
    // typing at about 40 words a minute versus speaking at about 150
    let saved = (week as f32 / 40.0 - week as f32 / 150.0).round() as i64;
    app.set_saved(if saved >= 60 { format!("{} h {} m", saved / 60, saved % 60) } else { format!("{saved} min") }.into());
    let when = |e: &history::Entry| match today - e.day {
        0 => e.time.clone(),
        1 => format!("Yesterday {}", e.time),
        n if n < 7 => format!("{} {}", WD[e.day.rem_euclid(7) as usize], e.time),
        n => format!("{n} days ago"),
    };
    app.set_recent(items(all.iter().take(4).map(|e| (when(e), e.text.replace('\n', " "))).collect()));
    app.set_history(items(all.iter().map(|e| (when(e), e.text.clone())).collect()));
    let s = crate::util::load_json("settings.json");
    show_styles(app);
    app.set_version(env!("CARGO_PKG_VERSION").into());
    app.set_cleanup_on(s["cleanup"].as_bool().unwrap_or(true));
    app.set_words_on(s["pill_words"].as_bool().unwrap_or(true));
    app.set_groq_left(groq_left().into());
    let args: Vec<String> = std::env::args().collect();
    let bg = args.iter().position(|x| x == "--bg").and_then(|i| args.get(i + 1)).and_then(|p| p.parse::<u32>().ok());
    let mb = bg.map(crate::util::process_mb).unwrap_or(0);
    app.set_ram(if mb > 0 { format!("{mb} MB") } else { String::new() }.into());
    let speak = match s["speak"].as_str().unwrap_or("en") { "hinglish" => "Hinglish", "mixed" => "Hindi + English", _ => "English" };
    let mic = s["mic"].as_str().filter(|m| !m.is_empty()).unwrap_or("Windows default");
    let polish = if !crate::util::key("groq").is_empty() { "On" } else { "Off: no Groq key" };
    app.set_setup(items(vec![
        ("You speak".into(), speak.into()),
        ("Shortcut".into(), "Ctrl + Win".into()),
        ("Microphone".into(), mic.into()),
        ("Clean-up".into(), polish.into()),
    ]));
}

fn mask(k: &str) -> String {
    let c: Vec<char> = k.chars().collect();
    if c.len() < 10 { return "••••".into(); }
    format!("{}••••••{}", c[..4].iter().collect::<String>(), c[c.len() - 3..].iter().collect::<String>())
}

fn show_keys(app: &App) {
    let get = |n: &str| { let k = crate::util::key(n); if k.is_empty() { String::new() } else { mask(&k) } };
    app.set_dg_saved(get("deepgram").into());
    app.set_groq_saved(get("groq").into());
}

static DG_BAL: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
const WM_BALANCE: u32 = 0x8000 + 7;

/// What is left on the Deepgram account. Needs a key with admin or owner rights; read once per opening.
fn deepgram_balance() -> String {
    let k = crate::util::key("deepgram");
    if k.is_empty() { return "Add your Deepgram key first".into(); }
    let t = std::time::Duration::from_secs(8);
    let get = |url: &str| ureq::get(url).timeout(t).set("Authorization", &format!("Token {k}")).call();
    let projects: serde_json::Value = match get("https://api.deepgram.com/v1/projects") {
        Ok(r) => serde_json::from_str(&r.into_string().unwrap_or_default()).unwrap_or_default(),
        Err(ureq::Error::Status(..)) => return "This key can't read the balance".into(),
        Err(_) => return "Can't check right now".into(),
    };
    let Some(id) = projects["projects"][0]["project_id"].as_str() else { return "No project on this key".into() };
    match get(&format!("https://api.deepgram.com/v1/projects/{id}/balances")) {
        Ok(r) => {
            let v: serde_json::Value = serde_json::from_str(&r.into_string().unwrap_or_default()).unwrap_or_default();
            let list = v["balances"].as_array().cloned().unwrap_or_default();
            if list.is_empty() { return "No credit left".into(); }
            let amount: f64 = list.iter().filter_map(|b| b["amount"].as_f64()).sum();
            let units = list[0]["units"].as_str().unwrap_or("usd");
            if units.eq_ignore_ascii_case("usd") { format!("${amount:.2} left") } else { format!("{amount:.0} {units} left") }
        }
        Err(ureq::Error::Status(..)) => "This key can't read the balance. It needs admin rights.".into(),
        Err(_) => "Can't check right now".into(),
    }
}

/// Asks the service whether the key works, before saving it.
fn check_key(deepgram: bool, k: &str) -> Result<(), String> {
    let t = std::time::Duration::from_secs(8);
    let r = if deepgram {
        ureq::get("https://api.deepgram.com/v1/projects").timeout(t).set("Authorization", &format!("Token {k}")).call()
    } else {
        ureq::get("https://api.groq.com/openai/v1/models").timeout(t).set("Authorization", &format!("Bearer {k}")).call()
    };
    match r {
        Ok(_) => Ok(()),
        Err(ureq::Error::Status(401 | 403, _)) => Err("This key was not accepted. Copy it again, the whole key.".into()),
        Err(ureq::Error::Status(c, _)) => Err(format!("The service answered {c}. Try again in a minute.")),
        Err(_) => Err("Could not reach the service. Check your internet and try again.".into()),
    }
}


pub fn run(measure: bool) {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let win = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        if slint::platform::set_platform(Box::new(Plat(win.clone()))).is_err() { return; }
        let app = App::new().unwrap();
        let mut px = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(64, 64);
        px.make_mut_bytes().copy_from_slice(include_bytes!("../assets/logo-64.rgba"));
        app.set_logo(slint::Image::from_rgba8(px));
        fill(&app);
        let weak = app.as_weak();
        app.on_copy(move |i| {
            if let Some(a) = weak.upgrade() {
                if let Some(it) = a.get_history().row_data(i as usize) { crate::paste::copy(&it.text); }
            }
        });
        app.set_glass(glass_level());
        let weak = app.as_weak();
        let weak2 = app.as_weak();
        app.on_set_flag(move |name, on| {
            crate::util::save_setting(name.as_str(), serde_json::json!(on));
            if let Some(a) = weak2.upgrade() {
                match name.as_str() {
                    "cleanup" => a.set_cleanup_on(on),
                    "pill_words" => a.set_words_on(on),
                    _ => {}
                }
            }
        });
        app.on_open_url(move |u| {
            let url = crate::tray::wide(u.as_str());
            let op = crate::tray::wide("open");
            unsafe { windows_sys::Win32::UI::Shell::ShellExecuteW(std::ptr::null_mut(), op.as_ptr(), url.as_ptr(), std::ptr::null(), std::ptr::null(), 1); }
        });
        app.on_set_glass(move |g| {
            crate::util::save_setting("glass", serde_json::json!(g));
            if let Some(a) = weak.upgrade() {
                a.set_glass(g);
                let hwnd = HWND_MAIN.load(std::sync::atomic::Ordering::Relaxed) as HWND;
                a.global::<T>().set_glass(g);
                redraw(hwnd);
            }
        });
        app.on_star(move || {
            let url = crate::tray::wide("https://github.com/utkarshalpha/sondar");
            let op = crate::tray::wide("open");
            unsafe { windows_sys::Win32::UI::Shell::ShellExecuteW(std::ptr::null_mut(), op.as_ptr(), url.as_ptr(), std::ptr::null(), std::ptr::null(), 1); }
        });
        let weak = app.as_weak();
        app.on_save_style(move || {
            let Some(a) = weak.upgrade() else { return };
            let name: String = a.get_d_name().trim().chars().take(30).collect();
            let rules: String = a.get_d_rules().trim().chars().take(600).collect();
            let old = a.get_editing().to_string();
            let mut list = crate::styles::mine();
            let taken = ["formal", "prompt", "gen z", "clean"].contains(&name.to_lowercase().as_str())
                || list.iter().any(|(n, _)| n.eq_ignore_ascii_case(&name) && !n.eq_ignore_ascii_case(&old));
            let err = if name.is_empty() { "Give it a name." } else if rules.is_empty() { "Say how it should sound." }
                else if taken { "That name is already used." } else if old.is_empty() && list.len() >= 6 { "You can keep up to 6 styles." } else { "" };
            a.set_style_error(err.into());
            if !err.is_empty() { return; }
            match list.iter_mut().find(|(n, _)| *n == old) {
                Some(e) if !old.is_empty() => *e = (name.clone(), rules),
                _ => list.push((name.clone(), rules)),
            }
            crate::styles::save_mine(&list);
            crate::util::save_setting("mode", serde_json::json!(format!("u:{name}")));
            a.set_making(false);
            show_styles(&a);
        });
        let weak = app.as_weak();
        app.on_delete_style(move |name| {
            let Some(a) = weak.upgrade() else { return };
            let mut list = crate::styles::mine();
            list.retain(|(n, _)| n.as_str() != name.as_str());
            crate::styles::save_mine(&list);
            if crate::util::load_json("settings.json")["mode"].as_str() == Some(&format!("u:{name}")) {
                crate::util::save_setting("mode", serde_json::json!("formal"));
            }
            a.set_making(false);
            show_styles(&a);
        });
        let weak = app.as_weak();
        app.on_pick_style(move |m| {
            crate::util::save_setting("mode", serde_json::json!(m.as_str()));
            if let Some(a) = weak.upgrade() { show_styles(&a); }
        });
        app.set_words(word_model(crate::util::words()));
        let weak = app.as_weak();
        app.on_add_word(move || {
            let Some(a) = weak.upgrade() else { return };
            let w = a.get_draft().trim().to_string();
            if !w.is_empty() {
                let mut list = crate::util::words();
                if !list.iter().any(|x| x.eq_ignore_ascii_case(&w)) {
                    list.insert(0, w);
                    crate::util::save_setting("words", serde_json::json!(list));
                }
                a.set_words(word_model(list));
            }
            a.set_draft("".into());
        });
        let weak = app.as_weak();
        app.on_remove_word(move |i| {
            let Some(a) = weak.upgrade() else { return };
            let mut list = crate::util::words();
            if (i as usize) < list.len() {
                list.remove(i as usize);
                crate::util::save_setting("words", serde_json::json!(list));
            }
            a.set_words(word_model(list));
        });
        show_keys(&app);
        if app.get_dg_saved().is_empty() { app.set_page(4); }
        let weak = app.as_weak();
        app.on_save_key(move |which| {
            let Some(a) = weak.upgrade() else { return };
            let dg = which.as_str() == "deepgram";
            let k = if dg { a.get_dg_draft() } else { a.get_groq_draft() }.trim().to_string();
            let (ok, msg) = if k.is_empty() { (false, "Paste a key first.".to_string()) }
                else if !crate::util::key_shape_ok(&k) { (false, "That doesn't look like a key. Copy only the key, nothing around it.".to_string()) } else {
                match check_key(dg, &k) {
                    Ok(()) if !crate::util::set_key(if dg { "deepgram" } else { "groq" }, &k) => (false, "Could not save the key safely. Try again.".into()),
                    Ok(()) => {
                        // the key was pasted from the clipboard: don't leave it lying there
                        if crate::paste::get_text().is_some_and(|c| String::from_utf16_lossy(&c).trim_end_matches(char::from(0)).trim() == k) { crate::paste::copy(""); }
                        (true, if dg { "Saved and working. Press Ctrl + Win anywhere and talk.".into() } else { "Saved and working. Clean-up and styles are on.".into() })
                    }
                    Err(e) => (false, e),
                }
            };
            if dg { a.set_dg_ok(ok); a.set_dg_msg(msg.into()); if ok { a.set_dg_draft("".into()); } }
            else { a.set_groq_ok(ok); a.set_groq_msg(msg.into()); if ok { a.set_groq_draft("".into()); } }
            show_keys(&a);
            fill(&a);
        });
        app.on_get_key(|which| {
            let url = if which.as_str() == "deepgram" { "https://console.deepgram.com/signup" } else { "https://console.groq.com/keys" };
            unsafe { windows_sys::Win32::UI::Shell::ShellExecuteW(std::ptr::null_mut(), crate::tray::wide("open").as_ptr(), crate::tray::wide(url).as_ptr(), std::ptr::null(), std::ptr::null(), 1); }
        });
        let weak = app.as_weak();
        app.on_copy_link(move || {
            crate::paste::copy("https://github.com/utkarshalpha/sondar");
            if let Some(a) = weak.upgrade() { a.set_copied(true); }
        });
        app.show().unwrap();

        let inst = GetModuleHandleW(std::ptr::null());
        let cls = wide(CLASS);
        let wc = WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: inst, lpszClassName: cls.as_ptr(), hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
                             hbrBackground: GetStockObject(BLACK_BRUSH) as _, ..std::mem::zeroed() };
        RegisterClassW(&wc);
        let title = wide("Sondar");
        let style = WS_CAPTION | WS_THICKFRAME | WS_MINIMIZEBOX | WS_MAXIMIZEBOX;
        let hwnd = CreateWindowExW(0, cls.as_ptr(), title.as_ptr(), style, CW_USEDEFAULT, CW_USEDEFAULT, 1100, 720,
                                   std::ptr::null_mut(), std::ptr::null_mut(), inst, std::ptr::null());
        let dpi = GetDpiForWindow(hwnd);
        let scale = dpi as f32 / 96.0;
        SendMessageW(hwnd, WM_SETICON, ICON_BIG as usize, icon(GetSystemMetricsForDpi(SM_CXICON, dpi)) as isize);
        SendMessageW(hwnd, WM_SETICON, ICON_SMALL as usize, icon(GetSystemMetricsForDpi(SM_CXSMICON, dpi)) as isize);
        win.window().dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: scale });
        ST.with(|s| *s.borrow_mut() = Some(State { win: win.clone(), app: app.clone_strong(), buf: vec![], w: 0, h: 0, scale, hover: 0, pressed: 0 }));

        let m = MARGINS { cxLeftWidth: -1, cxRightWidth: -1, cyTopHeight: -1, cyBottomHeight: -1 };
        DwmExtendFrameIntoClientArea(hwnd, &m);
        HWND_MAIN.store(hwnd as isize, std::sync::atomic::Ordering::Relaxed);
        apply_theme(hwnd);
        let round: i32 = 2;
        DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE as u32, &round as *const _ as _, 4);
        let mut wa: RECT = std::mem::zeroed();
        SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut wa as *mut _ as _, 0);
        let (aw, ah) = (wa.right - wa.left, wa.bottom - wa.top);
        let w = ((900.0 * scale) as i32).min(aw * 92 / 100);
        let h = ((620.0 * scale) as i32).min(ah * 92 / 100);
        SetWindowPos(hwnd, std::ptr::null_mut(), wa.left + (aw - w) / 2, wa.top + (ah - h) / 2, w, h, SWP_NOZORDER | SWP_FRAMECHANGED);
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
        if measure { SetTimer(hwnd, 1, 12000, None); }
        let h = hwnd as isize;
        std::thread::spawn(move || {
            let b = deepgram_balance();
            *DG_BAL.lock().unwrap() = Some(b);
            PostMessageW(h as HWND, WM_BALANCE, 0, 0);
        });

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            if msg.message == WM_BALANCE {
                if let Some(b) = DG_BAL.lock().unwrap().take() { app.set_dg_balance(b.into()); }
                redraw(hwnd);
                continue;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
