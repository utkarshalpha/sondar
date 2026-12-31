//! How the dashboard and the setup window look: markup only. What the parts do is in dashboard.rs and setup.rs, the
//! window around them in window.rs. Text is 24, 22, 17, 14, 13 or 12 px, spaces go in steps of 4 px.

slint::slint! {
    #[edition = "1.19"]

    export struct Item { when: string, text: string, short: string, long: bool, note: string }
    export struct MyStyle { name: string, rules: string }

    // the colours, and what the window tells its parts
    export global T {
        in-out property <bool> dark;
        in-out property <int> glass: 0;     // 0 clear, 1 light, 2 balanced, 3 frosted
        in-out property <bool> solid;       // this Windows has no glass
        in-out property <bool> calm;        // Windows is set to show no animations
        in-out property <bool> keys;        // the keyboard was used last: show where you are
        in-out property <bool> touch;       // a finger, not a mouse: dragging scrolls
        in-out property <bool> esc-used;    // the box you write in has taken Esc
        in-out property <bool> writes;      // the keyboard is in a box
        in-out property <bool> one-line;    // and that box has one line only
        in-out property <length> caret-x;   // where the text cursor is in the window
        in-out property <length> caret-y;
        in-out property <length> room: 900px;   // how wide the window is
        in-out property <int> cursor;       // 0 arrow, 1 hand, 2 text
        in-out property <int> hover;        // window buttons: 1 minimize, 2 maximize, 3 close
        in-out property <int> pressed;
        in-out property <bool> is-max;

        out property <duration> quick: calm ? 0ms : 120ms;
        // left and right of a page; in a very wide window lines would get too long to read
        out property <length> pad: max(16px, (room - 1204px) / 2);
        // each reads at least 4.5 to 1 over the lightest and the darkest glass
        out property <color> ink: dark ? #F5F7FF : #0B1533;
        out property <color> sub: dark ? #EEF2FFC4 : #0B1533B8;
        out property <color> link: dark ? #8AB0FF : #1B4FCB;
        out property <color> bad: dark ? #FF9A9D : #B4232A;
        out property <color> ok: dark ? #4ADE90 : #136C35;
        out property <color> blue: #2F6BF0;
        // our tint over Windows' blur
        out property <color> base: solid ? (dark ? #1C2030 : #F3F6FF)
            : glass == 0 ? transparent
            : glass == 1 ? (dark ? #1C203040 : #F3F6FF40)
            : glass == 2 ? (dark ? #1C203080 : #F3F6FF80)
            : (dark ? #1C2030BC : #F3F6FFBC);
        out property <color> side: dark ? #ffffff0d : #ffffff30;
        out property <color> main: dark ? #ffffff08 : #ffffff1c;
        out property <color> edge: dark ? #ffffff1a : #ffffff70;
        out property <color> line: dark ? #ffffff1a : #0E1A3A1a;
        out property <color> box: dark ? #ffffff5c : #0E1A3A7a;
        out property <color> card: dark ? #161C3090 : #ffffff8c;
        out property <color> navon: dark ? #ffffff1f : #ffffffb0;
        out property <color> navhover: dark ? #ffffff12 : #0E1A3A0d;
        out property <color> chip: dark ? #ffffff10 : #0E1A3A0d;
        out property <color> chiphover: dark ? #ffffff1c : #0E1A3A1c;
        out property <color> chipdown: dark ? #ffffff2e : #0E1A3A30;
        out property <color> glyph: dark ? #ffffff : #1B1B1B;
        out property <color> caphover: dark ? #ffffff14 : #00000012;
        out property <color> hero: dark ? #1D3C9CCC : #0B1A44D8;
        out property <color> barsoft: dark ? #6E95FF40 : #2F6BF045;
    }

    // ------------------------------------------------------------------ the title bar

    component CapBtn inherits Rectangle {
        in property <int> n;
        property <bool> hot: T.hover == n;
        property <bool> down: T.pressed == n;
        property <color> pen: hot && n == 3 ? #ffffff : T.glyph;
        width: 46px;
        background: !hot ? transparent : n == 3 ? (down ? #A52314 : #C42B1C) : down ? T.chiphover : T.caphover;
        Text { text: n == 1 ? "\u{e921}" : n == 3 ? "\u{e8bb}" : T.is-max ? "\u{e923}" : "\u{e922}"; // the signs Windows itself uses
            font-family: "Segoe MDL2 Assets"; font-size: 10px; color: root.pen; }
    }

    component TitleBar inherits HorizontalLayout {
        in property <image> logo;
        in property <string> title;
        in property <bool> can-max: true;
        height: 40px;
        HorizontalLayout { padding-left: 16px; spacing: 8px;
            VerticalLayout { alignment: center; Image { source: root.logo; width: 20px; height: 20px; } }
            Text { text: root.title; font-size: 14px; font-weight: 700; color: T.ink; vertical-alignment: center; }
        }
        Rectangle { }
        CapBtn { n: 1; }
        if root.can-max: CapBtn { n: 2; }
        CapBtn { n: 3; }
    }

    // ------------------------------------------------------------------ parts you can press

    // with the mouse, or with Tab and then Space or Enter
    component Tap inherits Rectangle {
        in property <bool> enabled: true;
        in property <bool> tab: true;       // Tab stops here
        in property <length> gap: 2px;      // from its edge to the ring that shows where you are; below 0: inside
        in property <length> side: gap;     // the same, left and right
        in property <bool> take;            // turns true: the keyboard comes back here
        in property <bool> enter: true;     // Enter presses it too, not only Space
        in property <color> ring: T.ink;
        out property <bool> hot: ta.has-hover;
        out property <bool> down: ta.pressed;
        callback clicked;
        forward-focus: fs;
        init => { if (root.take) { fs.focus(); } }
        changed take => { if (root.take) { fs.focus(); } }
        fs := FocusScope {
            // as large as the ring, so that all of the ring comes into view
            x: -root.side - 2px; y: -root.gap - 2px;
            width: root.width + 2 * root.side + 4px; height: root.height + 2 * root.gap + 4px;
            enabled: root.enabled;
            focus-on-click: false;
            focus-on-tab-navigation: root.tab;
            changed has-focus => { if (self.has-focus) { T.writes = false; } }
            key-pressed(e) => {
                if (e.text != " " && !(root.enter && e.text == Key.Return)) { return EventResult.reject; }
                if (!e.repeat) { root.clicked(); }
                return EventResult.accept;
            }
        }
        ta := TouchArea {
            enabled: root.enabled;
            clicked => { fs.focus(); root.clicked(); }
            pointer-event(e) => { if (e.kind == PointerEventKind.move) { T.cursor = 1; } }
        }
        @children
        Rectangle {
            x: -root.side - 2px; y: -root.gap - 2px;
            width: root.width + 2 * root.side + 4px; height: root.height + 2 * root.gap + 4px;
            border-radius: max(0px, root.border-radius + root.gap + 2px);
            border-width: fs.has-focus && T.keys ? 2px : 0px; border-color: root.ring;
        }
    }

    component Btn inherits Tap {
        in property <string> label;
        in property <int> look;             // 0 quiet, 1 the main one, 2 deletes something
        width: txt.preferred-width + 24px; height: 28px; border-radius: 8px;
        background: !root.enabled ? T.chip
            : root.look == 1 ? (root.down ? #1C48B8 : root.hot ? #2559D9 : T.blue)
            : root.look == 2 ? (root.down ? #8C171C : root.hot ? #A91F24 : #C62A2F)
            : root.down ? T.chipdown : root.hot ? T.chiphover : T.chip;
        txt := Text { text: root.label; font-size: 13px; font-weight: 600; color: !root.enabled ? T.sub : root.look > 0 ? #ffffff : T.ink; }
    }

    component Link inherits Tap {
        in property <string> label;
        width: txt.preferred-width; height: 18px; border-radius: 4px;
        txt := Text { text: root.label; font-size: 13px; font-weight: 600; color: root.hot ? T.ink : T.link; }
    }

    component Nav inherits Tap {
        in property <string> label;
        in property <bool> on;
        height: 34px; border-radius: 8px;
        background: root.on ? T.navon : root.down ? T.chiphover : root.hot ? T.navhover : transparent;
        animate background { duration: T.quick; }
        Text { x: 12px; height: parent.height; text: root.label; font-size: 14px; font-weight: 600; color: T.ink; vertical-alignment: center; }
    }

    component Switch inherits Tap {
        in property <string> label;
        in property <string> what;
        in property <bool> on;
        callback flipped(bool);
        gap: 4px; border-radius: 4px;
        clicked => { root.flipped(!root.on); }
        HorizontalLayout { spacing: 16px;
            VerticalLayout { alignment: center; spacing: 2px; horizontal-stretch: 1; padding-top: 6px; padding-bottom: 6px;
                Text { text: root.label; font-size: 14px; font-weight: 700; color: root.enabled ? T.ink : T.sub; wrap: word-wrap; }
                Text { text: root.what; font-size: 12px; color: T.sub; wrap: word-wrap; }
            }
            VerticalLayout { alignment: center;
                Rectangle { width: 40px; height: 22px; border-radius: 11px; opacity: root.enabled ? 1 : 0.5;
                    background: root.on ? (root.down ? #1C48B8 : root.hot ? #2559D9 : T.blue) : root.down ? T.chipdown : root.hot ? T.chiphover : T.chip;
                    border-width: root.on ? 0px : 1px; border-color: T.box;
                    animate background { duration: T.quick; }
                    Rectangle { x: root.on ? 20px : 2px; y: 2px; width: 18px; height: 18px; border-radius: 9px;
                        background: root.on ? #ffffff : T.sub;
                        animate x { duration: T.quick; }
                    }
                }
            }
        }
    }

    // one of several: a dot, a name, a line on what it is
    // a thin line: always a whole number of points on the screen, so that all of them are equally thin
    component Line inherits Rectangle { height: max(1, floor(1px / 1phx + 0.01)) * 1phx; background: T.line; }

    component Choice inherits Tap {
        in property <string> name;
        in property <string> what;
        in property <bool> on;
        in property <bool> first;
        in property <length> column: 64px;
        in property <bool> large;           // on Styles: a larger name
        in property <int> lines: 2;         // how much of the text is shown
        gap: -4px; border-radius: 8px;
        background: root.down ? T.chiphover : root.hot ? T.chip : transparent;
        animate background { duration: T.quick; }
        VerticalLayout { padding: 12px; padding-left: 16px; padding-right: 16px; spacing: 8px;
            HorizontalLayout { spacing: 10px;
                VerticalLayout { alignment: start; padding-top: 1px;
                    Rectangle { width: 18px; height: 18px; border-radius: 9px; border-width: 2px; border-color: root.on ? T.blue : T.sub;
                        Rectangle { width: 8px; height: 8px; border-radius: 4px; background: root.on ? T.blue : transparent; } }
                }
                Text { text: root.name; font-size: root.large ? 15px : 14px; font-weight: root.large ? 700 : 600; color: T.ink; min-width: root.column; }
                VerticalLayout { padding-top: root.large ? 2px : 1px; horizontal-stretch: 1;
                    Text { text: root.what; font-size: 13px; color: T.sub; wrap: word-wrap; max-lines: root.lines; overflow: elide; }
                }
            }
            @children
        }
        if !root.first: Line { y: 0px; }
    }

    // ------------------------------------------------------------------ parts you write in

    component Field inherits Rectangle {
        in property <string> hint;
        in property <bool> secret;
        in property <bool> tall;            // several lines, and it grows with them
        in-out property <string> text <=> ti.text;
        callback entered;
        callback edited;
        forward-focus: ti;
        height: tall ? max(96px, ti.preferred-height + 20px) : 36px;
        border-radius: 8px; background: T.chip;
        border-width: ti.has-focus ? 2px : 1px; border-color: ti.has-focus ? T.blue : T.edge;
        ta := TouchArea {
            // around the text, not behind it: the text itself keeps the mouse
            clicked => { ti.focus(); }
            changed has-hover => { if (self.has-hover) { T.cursor = 2; } }
            changed mouse-x => { T.cursor = 2; }
            changed mouse-y => { T.cursor = 2; }
            inside := Rectangle { x: 12px; width: root.width - 24px; height: root.height; clip: true;
                ti := TextInput {
                    property <length> shift;
                    changed has-focus => {
                        if (self.has-focus) { T.writes = true; T.one-line = !root.tall; T.caret-x = self.absolute-position.x; T.caret-y = self.absolute-position.y; }
                    }
                    x: root.tall ? 0px : min(0px, max(inside.width - self.width - 2px, self.shift));
                    y: root.tall ? 10px : 0px;
                    width: root.tall ? inside.width : max(inside.width - 2px, self.preferred-width);
                    height: root.tall ? self.preferred-height : inside.height;
                    vertical-alignment: root.tall ? TextVerticalAlignment.top : TextVerticalAlignment.center;
                    single-line: !root.tall; wrap: root.tall ? TextWrap.word-wrap : TextWrap.no-wrap;
                    input-type: root.secret ? InputType.password : InputType.text;
                    font-size: 14px; color: T.ink;
                    selection-background-color: T.blue; selection-foreground-color: #ffffff; text-cursor-width: 1px;
                    accepted => { root.entered(); }
                    edited => { root.edited(); }
                    key-pressed(e) => {
                        if (e.text == Key.Escape) { rest.focus(); T.esc-used = true; return EventResult.accept; }
                        return EventResult.reject;
                    }
                    cursor-position-changed(at) => {
                        if (self.has-focus) { T.caret-x = self.absolute-position.x + at.x; T.caret-y = self.absolute-position.y + at.y; }
                        if (at.x + self.shift < 0px) { self.shift = -at.x; }
                        else if (at.x + self.shift > inside.width - 2px) { self.shift = inside.width - 2px - at.x; }
                    }
                }
            }
        }
        // after Esc the keyboard is nowhere to be seen, and Tab goes on from here
        rest := FocusScope { width: 0px; height: 0px; focus-on-click: false; focus-on-tab-navigation: false; changed has-focus => { if (self.has-focus) { T.writes = false; } } }
        if ti.text == "": Text { x: 13px; y: root.tall ? 10px : 0px; width: root.width - 26px; height: root.tall ? root.height - 20px : root.height;
            text: root.hint; font-size: 14px; color: T.sub; wrap: root.tall ? TextWrap.word-wrap : TextWrap.no-wrap; overflow: elide;
            vertical-alignment: root.tall ? TextVerticalAlignment.top : TextVerticalAlignment.center; }
    }

    component KeyBox inherits VerticalLayout {
        in property <string> name;
        in property <string> what;
        in property <bool> needed;
        in property <string> saved;
        in property <bool> replacing;       // there is one, and you want another
        in property <bool> wait;            // a key is being checked: one thing at a time
        in property <bool> take;
        in-out property <string> msg;
        in property <bool> ok;
        in property <bool> busy;
        in-out property <string> draft;
        property <bool> sent;               // you went to get a key, so pasting it comes next
        callback save;
        callback get;
        callback replace(bool);
        spacing: 8px;
        HorizontalLayout { spacing: 8px; height: 28px;
            Text { text: root.name; font-size: 14px; font-weight: 700; color: T.ink; vertical-alignment: center; }
            Text { text: root.saved == "" ? "Not added yet" : "Saved:  " + root.saved; font-size: 12.5px; color: root.saved == "" ? T.bad : T.sub;
                vertical-alignment: center; horizontal-stretch: 1; overflow: elide; }
            if root.saved == "" || root.replacing: Btn { label: root.saved == "" ? "Get a free key" : "Get a new key";
                look: root.needed && root.saved == "" && !root.sent && root.draft == "" ? 1 : 0; clicked => { root.sent = true; root.get(); } }
            if root.saved != "": Btn { label: root.replacing ? "Cancel" : "Replace"; enabled: root.replacing || !root.wait;
                take: root.take; clicked => { root.replace(!root.replacing); } }
        }
        Text { text: root.what; font-size: 12px; color: T.sub; wrap: word-wrap; }
        if root.saved == "" || root.replacing: HorizontalLayout { spacing: 8px;
            Field { hint: "Paste your " + (root.replacing ? "new " : "") + root.name + " key here"; secret: true;
                horizontal-stretch: 1; text <=> root.draft; entered => { root.save(); } edited => { root.msg = ""; } init => { if (root.replacing) { self.focus(); } } }
            Btn { width: 96px; height: 36px; look: root.sent || root.draft != "" ? 1 : 0; enabled: !root.busy;
                label: root.busy ? "Checking" : root.draft == "" ? "Paste" : "Save"; clicked => { root.save(); } }
        }
        if root.msg != "": Text { text: root.msg; font-size: 12px; font-weight: 600; color: root.ok ? T.ok : T.bad; wrap: word-wrap; }
    }
    // one line: what it is, what it says, and maybe a button
    component Fact inherits HorizontalLayout {
        in property <string> name;
        in property <string> says;
        in property <string> action;
        callback act;
        spacing: 10px; height: root.action == "" ? 24px : 28px;
        Text { text: root.name; width: 120px; font-size: 12px; color: T.sub; vertical-alignment: center; }
        Text { text: root.says; font-size: 13.5px; font-weight: 600; color: T.ink; vertical-alignment: center; horizontal-stretch: 1; overflow: elide; }
        if root.action != "": Btn { label: root.action; clicked => { root.act(); } }
    }
    component AboutRow inherits HorizontalLayout {
        in property <string> label;
        in property <string> action;
        callback act;
        spacing: 10px; height: 30px;
        Text { text: root.label; font-size: 13.5px; color: T.ink; vertical-alignment: center; horizontal-stretch: 1; overflow: elide; }
        VerticalLayout { alignment: center; Btn { label: root.action; clicked => { root.act(); } } }
    }
    // one of a few to pick from
    component Pick inherits Tap {
        in property <string> label;
        in property <bool> on;
        height: 36px; border-radius: 9px;
        min-width: name.preferred-width + 12px; preferred-width: max(104px, name.preferred-width + 24px); max-width: max(104px, name.preferred-width + 24px);
        background: root.on ? T.blue : root.down ? T.chipdown : root.hot ? T.chiphover : T.chip;
        name := Text { text: root.label; font-size: 13.5px; font-weight: 700; color: root.on ? #ffffff : T.ink; }
    }

    // ------------------------------------------------------------------ pages

    component Bar inherits Rectangle {      // a thin scroll bar; you can drag it, or press beside it to go there
        in property <length> whole;
        in property <length> part;
        in-out property <length> at;        // 0 at the top, below 0 further down
        property <length> hidden: max(1px, whole - part);
        property <length> thumb: max(28px, part * (part / max(1px, whole)) - 8px);
        property <length> room: max(1px, part - thumb - 8px);
        width: 12px;
        visible: whole > part + 1px;
        ta := TouchArea {
            property <length> grip;
            pointer-event(e) => {
                if (e.kind == PointerEventKind.down) {
                    if (self.mouse-y < t.y || self.mouse-y > t.y + t.height) {
                        root.at = -max(0px, min(root.hidden, (self.mouse-y - 4px - root.thumb / 2) * (root.hidden / root.room)));
                    }
                    self.grip = self.mouse-y - t.y;
                }
            }
            moved => { root.at = -max(0px, min(root.hidden, (self.mouse-y - self.grip - 4px) * (root.hidden / root.room))); }
        }
        t := Rectangle {
            y: 4px + root.room * min(1, max(0, -root.at / root.hidden)); height: root.thumb;
            width: ta.has-hover || ta.pressed ? 6px : 4px; x: root.width - self.width - 3px;
            border-radius: self.width / 2; background: T.box;
        }
    }

    component Edge inherits Line { }    // there is more above it

    component Scroll inherits Rectangle {
        in property <length> top: 4px;
        in property <bool> form;            // something to fill in has opened at the top
        changed form => { if (self.form) { fl.content-y = 0px; } }
        vertical-stretch: 1; min-height: 0px;
        fl := Flickable { x: 0px; y: 0px;   // said here, so that what is on the page does not decide how wide it is
            mouse-drag-pan-enabled: T.touch;
            content-width: self.width; content-height: col.preferred-height;
            col := VerticalLayout { width: fl.width; padding: 16px; padding-left: T.pad; padding-right: T.pad;
                padding-top: root.top; spacing: 12px; alignment: start;
                @children
            }
        }
        Edge { y: 0px; visible: root.top < 16px && fl.content-y < -1px; }
        Bar { x: root.width - 12px; whole: fl.content-height; part: fl.height; at <=> fl.content-y; }
    }

    component ListView inherits Rectangle { // the name matters: Slint then builds only the rows you can see
        out property <length> visible-width <=> fl.width;
        out property <length> visible-height <=> fl.height;
        in-out property <length> content-width <=> fl.content-width;
        in-out property <length> content-height <=> fl.content-height;
        in-out property <length> content-x <=> fl.content-x;
        in-out property <length> content-y <=> fl.content-y;
        public function ensure-row-visible(row: int, behavior: ScrollBehavior) {}
        fl := Flickable { mouse-drag-pan-enabled: T.touch; @children }
        Edge { y: 0px; visible: fl.content-y < -1px; }
        Bar { x: root.width - 12px; whole: fl.content-height; part: fl.height; at <=> fl.content-y; }
    }

    component Head inherits HorizontalLayout {
        in property <string> title;
        in property <string> note;
        padding: 16px; padding-bottom: 12px; padding-left: T.pad; padding-right: T.pad; spacing: 12px;
        VerticalLayout { spacing: 4px; horizontal-stretch: 1;
            Text { text: root.title; font-size: 24px; font-weight: 700; color: T.ink; }
            if root.note != "": Text { text: root.note; font-size: 12.5px; color: T.sub; wrap: word-wrap; }
        }
        VerticalLayout { alignment: start; padding-top: 2px; @children }
    }

    component Page inherits VerticalLayout {
        in property <string> title;
        in property <string> note;
        in property <bool> form;
        Head { title: root.title; note: root.note; }
        Scroll { form: root.form; @children }
    }

    component Card inherits Rectangle {
        in property <string> title;
        in property <bool> tight;           // Home: the boxes and the list have to fit in the window
        background: T.card; border-radius: 12px; border-width: 1px; border-color: T.edge;
        VerticalLayout { padding: root.tight ? 14px : 16px; spacing: root.tight ? 9px : 12px; alignment: start;
            if root.title != "": Text { text: root.title; font-size: 17px; font-weight: 700; color: T.ink; min-height: root.tight ? 26px : 0px; vertical-alignment: center; }
            @children
        }
    }


    component Row inherits HorizontalLayout {
        in property <string> label;
        in property <string> what;
        in property <string> action;
        in property <bool> main;            // the one thing to do here
        callback act;
        spacing: 16px;
        VerticalLayout { alignment: center; spacing: 2px; horizontal-stretch: 1;
            Text { text: root.label; font-size: 14px; font-weight: 600; color: T.ink; wrap: word-wrap; }
            if root.what != "": Text { text: root.what; font-size: 13px; color: T.sub; wrap: word-wrap; }
        }
        if root.action != "": VerticalLayout { alignment: center; Btn { label: root.action; look: root.main ? 1 : 0; clicked => { root.act(); } } }
    }

    // the second step before something is deleted for good
    component Ask inherits HorizontalLayout {
        in property <string> question;
        in property <string> yes;
        callback no;
        callback sure;
        spacing: 8px;
        Text { text: root.question; font-size: 13px; font-weight: 600; color: T.ink; wrap: word-wrap; vertical-alignment: center; horizontal-stretch: 1; }
        VerticalLayout { alignment: center; stop := Btn { label: "Cancel"; clicked => { root.no(); } init => { self.focus(); } } }
        VerticalLayout { alignment: center; Btn { label: root.yes; look: 2; clicked => { root.sure(); } } }
    }

    component Key inherits Rectangle {
        in property <string> t;
        width: txt.preferred-width + 20px; height: 30px; border-radius: 7px;
        background: #CBC3B4;
        Rectangle { y: 0px; height: parent.height - 3px; border-radius: 7px; background: #FBF8F2; }
        txt := Text { y: 4px; text: root.t; font-size: 17px; font-weight: 600; color: #0E1A3A; }
    }
    component HKey inherits Rectangle {
        in property <string> t;
        width: txt.preferred-width + 14px; height: 22px; border-radius: 6px;
        background: #ffffff24; border-width: 1px; border-color: #ffffff30;
        txt := Text { text: root.t; font-size: 11px; font-weight: 700; color: #ffffff; }
    }
    component HText inherits Text { font-size: 12.5px; font-weight: 600; color: #ffffffe0; vertical-alignment: center; }

    // what you said, and what a style makes of it
    component Example inherits HorizontalLayout {
        in property <string> said;
        in property <string> wrote;
        in property <bool> on;
        spacing: 10px; padding-left: 28px;
        Rectangle { horizontal-stretch: 1; preferred-width: 100px; min-width: 100px; border-radius: 8px; background: T.chip;
            VerticalLayout { padding: 8px; padding-left: 10px; spacing: 2px; alignment: start;
                Text { text: "You say"; font-size: 10.5px; font-weight: 700; color: T.sub; }
                Text { text: "“" + root.said + "”"; font-size: 12.5px; color: T.sub; wrap: word-wrap; }
            } }
        VerticalLayout { alignment: center; Text { text: "→"; font-size: 16px; color: T.sub; } }
        Rectangle { horizontal-stretch: 1; preferred-width: 100px; min-width: 100px; border-radius: 8px; background: T.chip;
            border-width: 1px; border-color: root.on ? T.blue : T.edge;
            VerticalLayout { padding: 8px; padding-left: 10px; spacing: 2px; alignment: start;
                Text { text: "Sondar writes"; font-size: 10.5px; font-weight: 700; color: root.on ? T.blue : T.sub; }
                Text { text: root.wrote; font-size: 12.5px; font-weight: 600; color: T.ink; wrap: word-wrap; }
            } }
    }

    // small text in the middle of its column, also when it is a little wider than that
    component Under inherits Rectangle {
        in property <string> t;
        in property <bool> now;
        in property <bool> number;
        height: txt.preferred-height;
        txt := Text { x: (root.width - self.width) / 2; text: root.t; font-size: 10.5px; font-weight: root.number ? 600 : root.now ? 700 : 400; color: root.now ? T.ink : T.sub; }
    }

    component Stat inherits VerticalLayout {
        in property <string> number;
        in property <string> what;
        horizontal-stretch: 1; preferred-width: 100px; alignment: start;
        Text { text: root.number; font-size: 22px; font-weight: 700; color: T.link; }
        Text { text: root.what; font-size: 13px; color: T.sub; wrap: word-wrap; }
    }

    component HistoryRow inherits Rectangle {
        in property <Item> it;
        in property <bool> open;
        in property <bool> here;            // the keyboard is on this row
        in property <bool> copied;
        in property <bool> first;
        callback copy;
        callback toggle;
        height: lay.preferred-height;
        if !root.first: Line { y: 0px; x: T.pad; width: root.width - 2 * T.pad; }
        lay := HorizontalLayout { width: root.width; padding: 12px; padding-left: T.pad; padding-right: T.pad; spacing: 12px;
            VerticalLayout { alignment: start; padding-top: 6px; Text { text: root.it.when; width: 100px; font-size: 12px; font-weight: 600; color: T.sub; } }
            VerticalLayout { spacing: 4px; padding-top: 4px; alignment: start; horizontal-stretch: 1;
                // min-width: one endless word is broken too, and "Copy" keeps its place
                Text { text: root.open ? root.it.text : root.it.short; min-width: 0px; font-size: 14px; color: T.ink; wrap: word-wrap; }
                if root.it.note != "": Text { text: root.it.note; min-width: 0px; font-size: 12px; color: T.sub; wrap: root.open ? TextWrap.word-wrap : TextWrap.no-wrap; overflow: elide; }
                if root.it.long: HorizontalLayout { alignment: start; Link { tab: false; label: root.open ? "Show less" : "Show all"; clicked => { root.toggle(); } } }
            }
            VerticalLayout { alignment: start; Btn { tab: false; width: 72px; label: root.copied ? "Copied" : "Copy"; clicked => { root.copy(); } } }
        }
        Rectangle { x: T.pad - 8px; y: 3px; width: root.width - 2 * T.pad + 16px; height: root.height - 6px; border-radius: 8px; border-width: root.here ? 2px : 0px; border-color: T.ink; }
    }

    // ------------------------------------------------------------------ the dashboard

    export component App inherits Window {
        in property <image> logo;
        in property <string> version;
        in-out property <int> page;             // 0 Home, 1 History, 2 Styles, 3 Dictionary, 4 Settings, 5 Usage
        in-out property <string> asking;        // the open question: "history", or "style " and its name
        in-out property <bool> not-all;         // and the first try did not delete all of it
        in-out property <string> trouble;       // something could not be saved: said for a few seconds, on every page
        in property <string> damaged;           // a file of yours that cannot be read
        in-out property <bool> welcome;         // the first steps, until the key is there and you leave the page
        property <string> back-to;              // something has closed: the button that opened it gets the keyboard back
        // Home and Usage
        in property <bool> running: true;       // the part that waits for the shortcut
        in property <string> ram;
        in property <string> own-ram;
        in property <[float]> bars;
        in property <[string]> bar-labels;
        in property <[string]> days;
        in property <string> week;
        in property <string> week-words;       // the number alone
        in property <string> saved;
        in property <string> month;
        in property <string> groq-left;
        in property <string> balance;
        // History
        in property <[Item]> recent;
        in property <[Item]> history;
        in property <bool> history-held;        // another program has the file, it cannot be read right now
        in property <int> waiting;              // recordings that wait for the internet
        in-out property <int> open-row: -1;
        in-out property <int> copied-row: -1;
        in-out property <int> at-row;           // where the keyboard is
        // Styles
        in property <string> mode;
        in property <string> style-name;
        in property <string> style-note;
        in property <string> formal-for;    // what the two built-in styles are for
        in property <string> prompt-for;
        in property <bool> style-gone;          // the one you had picked is not there any more
        in property <[MyStyle]> my-styles;
        in-out property <bool> making;
        in-out property <string> editing;       // the name of the style being changed, or "" for a new one
        in-out property <string> d-name;
        in-out property <string> d-rules;
        in-out property <string> style-error;
        property <string> was-name;             // as the form opened
        property <string> was-rules;
        property <bool> warned;                 // closing now would throw away what you wrote, and you know it
        // Dictionary
        in property <[string]> words;
        in-out property <string> draft;
        in-out property <string> word-msg;
        in-out property <string> removed;       // the word you have just removed: it can come back
        in property <string> word-note;
        // Settings
        in property <string> dg-saved;
        in property <string> groq-saved;
        in property <bool> speechmatics;        // there is a key from version 1, but none for Deepgram
        in-out property <string> replacing;     // the key you are changing: "deepgram" or "groq"
        in-out property <string> dg-draft;
        in-out property <string> groq-draft;
        in-out property <string> dg-msg;
        in-out property <string> groq-msg;
        in property <bool> dg-ok;
        in property <bool> groq-ok;
        in property <bool> dg-busy;
        in property <bool> groq-busy;
        in property <string> speak: "en";
        in property <bool> cleanup;
        in property <bool> only-me;
        in property <bool> small-letters;
        in property <bool> pill-words;
        in property <bool> with-windows;
        in-out property <bool> link-copied;

        callback copy(int) -> bool;
        callback clear-history() -> bool;
        callback pick-style(string);
        callback save-style() -> bool;
        callback delete-style(string);
        callback add-word();
        callback remove-word(int);
        callback undo-word();
        callback save-key(string);
        callback set-text(string, string);      // a setting and its new value
        callback set-flag(string, bool);
        callback set-glass(int);
        callback go(string);                    // a page on the web or in Windows Settings
        callback copy-link() -> bool;
        callback licences();
        callback start-sondar();
        callback see-balance();

        property <bool> no-dg: dg-saved == "";
        property <bool> no-groq: groq-saved == "";
        property <bool> cleans: cleanup && !no-groq;
        out property <bool> checking: dg-busy || groq-busy;
        property <string> no-words: no-dg ? "Nothing yet. Add your Deepgram key first, then press Ctrl + Win and talk." : "Nothing yet. Press Ctrl + Win anywhere and talk.";

        public function open(p: int) {
            if (p != root.page) { T.writes = false; }
            // a key that is being checked goes on, and what came of it is there when you come back
            if (root.page == 4 && p != 4 && !root.checking) { root.replacing = ""; root.dg-msg = ""; root.groq-msg = ""; }
            root.page = p; root.welcome = root.no-dg; root.asking = ""; root.back-to = ""; root.copied-row = -1; root.link-copied = false; root.word-msg = ""; root.removed = "";
            if (p == 5) { root.see-balance(); }
        }
        // from a button that goes away with its page: Tab goes on at the top of the new one
        function visit(p: int) { root.open(p); page-top.focus(); }
        function ask(what: string) { root.making = false; root.not-all = false; root.back-to = ""; root.asking = what; }
        function edit-style(name: string, rules: string) {
            // a new one you had begun and not saved is still there
            if (name != "" || root.editing != "") { root.d-name = name; root.d-rules = rules; }
            root.was-name = name; root.was-rules = rules; root.warned = false;
            root.editing = name; root.style-error = ""; root.asking = ""; root.back-to = ""; root.making = true;
        }
        // false: a style is half written, and now the page says so. Closing once more throws it away
        public function may-close() -> bool {
            if (!root.making || root.warned || (root.d-name == root.was-name && root.d-rules == root.was-rules)) { return true; }
            root.open(2); root.warned = true;
            root.style-error = "This style is not saved yet. Save it, or close Sondar once more to throw it away.";
            return false;
        }
        function replace(which: string) {
            if (which == "deepgram") { root.dg-draft = ""; root.dg-msg = ""; } else { root.groq-draft = ""; root.groq-msg = ""; }
            root.back-to = ""; root.replacing = which;
        }
        // Esc or Cancel: closes what is open. false: nothing was, so the window may close
        public function back() -> bool {
            if (root.asking != "") { root.back-to = root.asking; root.asking = ""; if (root.back-to == "history" && root.history.length == 0) { page-top.focus(); } return true; }
            if (root.page == 2 && root.making) { root.back-to = root.editing == "" ? "new" : "edit " + root.editing; root.making = false; return true; }
            if (root.page == 4 && root.replacing != "") {
                if (root.replacing == "deepgram") { root.dg-msg = ""; } else { root.groq-msg = ""; }
                root.back-to = root.replacing; root.replacing = ""; return true;
            }
            return false;
        }

        background: transparent;
        default-font-family: "Segoe UI";
        Timer { interval: 1500ms; running: root.copied-row >= 0; triggered => { root.copied-row = -1; } }
        Timer { interval: 8s; running: root.trouble != ""; triggered => { root.trouble = ""; } }

        Rectangle { background: T.base; }
        VerticalLayout {
            TitleBar { logo: root.logo; title: "Sondar"; }
            HorizontalLayout {
                padding: 12px; padding-top: 0px; spacing: 12px;
                Rectangle { width: 168px; border-radius: 14px; background: T.side; border-width: 1px; border-color: T.edge;
                    VerticalLayout { padding: 12px; spacing: 4px;
                        Nav { label: "Home"; on: root.page == 0; clicked => { root.open(0); } }
                        Nav { label: "History"; on: root.page == 1; clicked => { root.open(1); } }
                        Nav { label: "Styles"; on: root.page == 2; clicked => { root.open(2); } }
                        Nav { label: "Dictionary"; on: root.page == 3; clicked => { root.open(3); } }
                        Nav { label: "Usage"; on: root.page == 5; clicked => { root.open(5); } }
                        Nav { label: "Settings"; on: root.page == 4; clicked => { root.open(4); } }
                        Rectangle { }
                        Nav { label: "★  Star on GitHub"; clicked => { root.go("https://github.com/utkarshalpha/sondar"); } }
                        HorizontalLayout { padding-left: 12px; Text { text: "Sondar " + root.version; font-size: 12px; color: T.sub; } }
                    }
                }
                Rectangle { border-radius: 14px; background: T.main; border-width: 1px; border-color: T.edge;
                    page-top := FocusScope { width: 0px; height: 0px; focus-on-click: false; focus-on-tab-navigation: false; }

                    // ------------------------------------------------ Home
                    if root.page == 0: Scroll { top: 16px;
                        if root.damaged != "": Card { Text { text: root.damaged; font-size: 13px; font-weight: 600; color: T.bad; wrap: word-wrap; } }
                        if root.no-dg: Card { title: "One step left";
                            Row { label: "Add your Deepgram key"; what: "It turns your voice into text. Without it Sondar cannot write."; action: "Add key"; main: true; act => { root.visit(4); } }
                        }
                        Rectangle { border-radius: 14px; background: T.hero;
                            VerticalLayout { padding: 20px; padding-bottom: 18px; spacing: 6px;
                                HorizontalLayout { spacing: 8px; height: 34px;
                                    Text { text: "Press"; font-size: 24px; font-weight: 700; color: #ffffff; vertical-alignment: center; }
                                    VerticalLayout { alignment: center; Key { t: "Ctrl"; } }
                                    VerticalLayout { alignment: center; Key { t: "Win"; } }
                                    Text { text: "and talk."; font-size: 24px; font-weight: 700; color: #ffffff; vertical-alignment: center; }
                                    Rectangle { horizontal-stretch: 1; }
                                    if root.running && root.ram != "": VerticalLayout { alignment: center;
                                        Rectangle { width: running-in.preferred-width + 34px; height: 26px; border-radius: 13px; background: #ffffff1c;
                                            Rectangle { x: 12px; width: 7px; height: 7px; border-radius: 3.5px; background: #45D483; }
                                            running-in := Text { x: 25px; text: "Running · " + root.ram; font-size: 11.5px; font-weight: 600; color: #ffffffd8; } } }
                                    if !root.running: VerticalLayout { alignment: center; Btn { label: "Start Sondar"; look: 1; ring: #ffffff; clicked => { root.start-sondar(); } } }
                                }
                                Text { font-size: 13px; color: #ffffffcc; wrap: word-wrap;
                                    text: !root.running ? "Sondar is off. Start it, then the keys work."
                                        : "Press them again and Sondar pastes it" + (root.cleans ? ", cleaned up," : "") + " wherever your cursor is."; }
                                Rectangle { height: 8px; }
                                HorizontalLayout { spacing: 22px; alignment: start; height: 22px;
                                    HorizontalLayout { spacing: 4px; HKey { t: "Ctrl"; } HKey { t: "Win"; } Rectangle { width: 2px; }
                                        HText { text: root.cleans ? "Clean" : "As you said it"; } }
                                    HorizontalLayout { spacing: 4px; HKey { t: "Ctrl"; } HKey { t: "Shift"; } HKey { t: "Win"; } Rectangle { width: 2px; }
                                        written-in := HText { text: root.style-name; max-width: 150px; overflow: elide; } }
                                    if T.room >= 800px || (root.cleans && written-in.preferred-width < 70px): HorizontalLayout { spacing: 4px; HKey { t: "Esc"; } Rectangle { width: 2px; } HText { text: "Cancel"; } }
                                }
                            }
                        }
                        HorizontalLayout { spacing: 12px;
                            Card { title: "This week"; tight: true; horizontal-stretch: 3; preferred-width: 100px;
                                HorizontalLayout { spacing: 6px;
                                    Text { text: root.week-words; font-size: 22px; font-weight: 700; color: T.ink; }
                                    // smaller letters, on the same line as the big ones
                                    VerticalLayout { alignment: end; padding-bottom: 2.4px; Text { text: root.week-words == "1" ? "word" : "words"; font-size: 13px; color: T.sub; } }
                                    VerticalLayout { alignment: end; padding-bottom: 2.4px; padding-left: 8px; horizontal-stretch: 1;
                                        Text { text: root.saved; min-width: 0px; font-size: 12px; color: T.sub; visible: self.width + 1px >= self.preferred-width; } }
                                }
                                HorizontalLayout { spacing: 6px; height: 104px;
                                    for h[i] in root.bars: VerticalLayout { alignment: end; spacing: 4px; horizontal-stretch: 1; preferred-width: 10px;
                                        Under { t: root.bar-labels[i]; now: i == 6; number: true; }
                                        Rectangle { height: max(3px, 64px * h); border-radius: 4px; background: i == 6 ? T.blue : T.barsoft; }
                                        Under { t: root.days[i]; now: i == 6; }
                                    }
                                }
                            }
                            Card { title: "Writing style"; tight: true; horizontal-stretch: 2; preferred-width: 100px;
                                Text { text: "Ctrl + Shift + Win writes in"; font-size: 12px; color: T.sub; overflow: elide; }
                                Text { text: root.style-name; font-size: 22px; font-weight: 700; color: T.blue; overflow: elide; }
                                Text { text: root.no-groq ? "Styles need a free Groq key." : root.style-note; height: 52px; font-size: 12.5px; color: T.sub; wrap: word-wrap; max-lines: 3; overflow: elide; }
                                HorizontalLayout { alignment: start; Btn { label: root.no-groq ? "Add key" : "Change style"; clicked => { root.visit(root.no-groq ? 4 : 2); } } }
                            }
                        }
                        Card { tight: true;
                            HorizontalLayout {
                                Text { text: "Recent"; font-size: 17px; font-weight: 700; color: T.ink; vertical-alignment: center; horizontal-stretch: 1; }
                                Btn { label: "All history"; clicked => { root.visit(1); } }
                            }
                            if root.recent.length == 0: Text { text: root.no-words; font-size: 13px; color: T.sub; wrap: word-wrap; }
                            for r in root.recent: HorizontalLayout { spacing: 12px; height: 24px;
                                Text { text: r.when; width: 92px; font-size: 12px; color: T.sub; vertical-alignment: center; }
                                Text { text: r.short; font-size: 13.5px; color: T.ink; overflow: elide; vertical-alignment: center; horizontal-stretch: 1; }
                            }
                        }
                    }

                    // ------------------------------------------------ History
                    if root.page == 1: VerticalLayout {
                        Head { vertical-stretch: 0; title: "History"; note: "Your last 200 dictations. This list is kept only on this PC.";
                            if root.history.length > 0: Btn { label: "Delete history"; enabled: root.asking == ""; take: root.back-to == "history"; clicked => { root.ask("history"); } }
                        }
                        if root.asking == "history": VerticalLayout { padding: 16px; padding-top: 0px; padding-left: T.pad; padding-right: T.pad;
                            Rectangle { border-radius: 12px; background: T.card; border-width: 1px; border-color: T.edge;
                                Ask { padding: 12px; padding-left: 16px; yes: root.not-all ? "Try again" : "Delete history";
                                    question: root.not-all ? "Not all of it could be deleted. Another program may have it open."
                                        : "Delete this list and the recordings Sondar has kept?" + (root.waiting > 0 ? " Those that still wait for the internet stay." : "") + " This cannot be undone.";
                                    no => { root.back(); } sure => { if (root.clear-history()) { root.asking = ""; page-top.focus(); } else { root.not-all = true; } } }
                            } }
                        if root.history.length == 0: VerticalLayout { vertical-stretch: 1; padding: 16px; padding-top: 0px; padding-left: T.pad; alignment: start;
                            Text { text: root.history-held ? "Your history cannot be read right now. Another program is using the file." : root.no-words; font-size: 14px; color: T.ink; wrap: word-wrap; }
                        }
                        if root.history.length > 0: list := FocusScope {
                            // one stop for Tab: the arrow keys walk through the rows, Enter copies, Space shows all of a long one
                            property <length> from;     // the upper and the lower edge of that row, if it is open
                            property <length> till;
                            property <length> above: root.open-row == root.at-row ? max(0px, -lv.content-y - self.from) : 0px;  // of an open row this much is hidden
                            property <length> below: root.open-row == root.at-row ? max(0px, self.till + lv.content-y - lv.visible-height) : 0px;
                            vertical-stretch: 1;
                            function to(row: int) { root.at-row = max(0, min(root.history.length - 1, row)); lv.ensure-row-visible(root.at-row, ScrollBehavior.instant); }
                            // first through a long open row, then on to the next
                            function go-down(rows: int, by: length) { if (self.below > 1px) { lv.content-y -= min(by, self.below); } else { self.to(root.at-row + rows); } }
                            function go-up(rows: int, by: length) { if (self.above > 1px) { lv.content-y += min(by, self.above); } else { self.to(root.at-row - rows); } }
                            function show-less(row: int) { root.open-row = -1; lv.ensure-row-visible(row, ScrollBehavior.instant); }
                            focus-on-click: false;
                            changed has-focus => { if (self.has-focus) { T.writes = false; } }
                            key-pressed(e) => {
                                if (e.text == Key.DownArrow) { self.go-down(1, 60px); }
                                else if (e.text == Key.UpArrow) { self.go-up(1, 60px); }
                                else if (e.text == Key.PageDown) { self.go-down(5, lv.visible-height * 0.8); }
                                else if (e.text == Key.PageUp) { self.go-up(5, lv.visible-height * 0.8); }
                                else if (e.text == Key.Home) { self.to(0); }
                                else if (e.text == Key.End) { self.to(root.history.length - 1); }
                                else if (e.text == Key.Return) { if (!e.repeat && root.copy(root.at-row)) { root.copied-row = root.at-row; } }
                                else if (e.text == " ") { if (!e.repeat) { if (root.open-row == root.at-row) { self.show-less(root.at-row); } else { root.open-row = root.at-row; } } }
                                else { return EventResult.reject; }
                                return EventResult.accept;
                            }
                            lv := ListView {
                                for h[i] in root.history: HistoryRow {
                                    width: lv.visible-width;
                                    it: h; first: i == 0; open: root.open-row == i; copied: root.copied-row == i; here: list.has-focus && T.keys && root.at-row == i;
                                    // mouse and keyboard mean the same row
                                    copy => { root.at-row = i; list.focus(); if (root.copy(i)) { root.copied-row = i; } }
                                    toggle => { root.at-row = i; list.focus(); if (self.open) { list.show-less(i); } else { root.open-row = i; } }
                                    property <bool> tells: self.open && root.at-row == i;
                                    function tell() { if (self.tells) { list.from = self.y; list.till = self.y + self.height; } }
                                    init => { self.tell(); }
                                    changed tells => { self.tell(); }
                                    changed y => { self.tell(); }
                                    changed height => { self.tell(); }
                                }
                            }
                        }
                    }

                    // ------------------------------------------------ Styles
                    if root.page == 2: Page { title: "Styles"; form: root.making;
                        note: (!root.cleans ? "Ctrl + Win pastes what you say as it is. Ctrl + Shift + Win writes it in the style you pick."
                            : "Ctrl + Win cleans up what you say, in the language you spoke. Ctrl + Shift + Win also writes it in the style you pick.")
                            + (root.style-gone ? "\nThe style you used before is not there any more. Formal is used now." : "");
                        if root.no-groq: Card {
                            Row { label: "Styles need a Groq key"; what: "It is free within daily limits."; action: "Add key"; act => { root.visit(4); } }
                        }
                        if root.making: Card { title: root.editing == "" ? "New style" : "Edit " + root.editing;
                            VerticalLayout { spacing: 4px;
                                Text { text: "Name"; font-size: 13px; font-weight: 600; color: T.ink; }
                                Field { hint: "For example LinkedIn or Client email"; text <=> root.d-name; entered => { rules.focus(); } edited => { root.style-error = ""; root.warned = false; } init => { self.focus(); } }
                            }
                            VerticalLayout { spacing: 4px;
                                Text { text: "How it should sound"; font-size: 13px; font-weight: 600; color: T.ink; }
                                rules := Field { tall: true; text <=> root.d-rules; edited => { root.style-error = ""; root.warned = false; }
                                    hint: "For example: short and friendly, no emojis, end with a question."; }
                            }
                            HorizontalLayout { spacing: 8px;
                                Text { text: root.style-error; font-size: 13px; font-weight: 600; color: T.bad; wrap: word-wrap; vertical-alignment: center; horizontal-stretch: 1; }
                                Btn { label: "Cancel"; clicked => { root.back(); } }
                                Btn { label: "Save style"; look: 1; clicked => { if (root.save-style()) { root.back(); } } }   // it is saved: nothing is left to keep
                            }
                        }
                        if !root.making: Rectangle { border-radius: 12px; background: T.card; border-width: 1px; border-color: T.edge; clip: true;
                            VerticalLayout {
                                Choice { name: "Formal"; what: root.formal-for; first: true; large: true;
                                    on: root.mode == "formal"; clicked => { root.pick-style("formal"); }
                                    Example { on: root.mode == "formal"; said: root.speak == "en" ? "hey the report is still not here, I asked three times, I need it by tomorrow morning" : "yaar report abhi tak nahi aayi, teen baar bola, kal subah tak chahiye";
                                        wrote: "I haven't received the report yet. I've asked three times now, so could you please send it by tomorrow morning?"; }
                                }
                                Choice { name: "Prompt"; what: root.prompt-for; large: true;
                                    on: root.mode == "prompt"; clicked => { root.pick-style("prompt"); }
                                    Example { on: root.mode == "prompt"; said: root.speak == "en" ? "there is an error when I sign in, maybe the token expires, don't change the code yet" : "login pe error aa raha hai, shayad token expire ho raha hai, abhi code mat badlo";
                                        wrote: "Signing in shows an error. I suspect the token is expiring. Investigate and tell me what you find, and don't change any code yet."; }
                                }
                                for st in root.my-styles: Choice { name: st.name; what: st.rules; large: true; lines: 1; on: root.mode == "u:" + st.name; clicked => { root.pick-style("u:" + st.name); }
                                    if root.asking != "style " + st.name: HorizontalLayout { padding-left: 28px; spacing: 8px; alignment: start;
                                        Btn { label: "Edit"; take: root.back-to == "edit " + st.name; clicked => { root.edit-style(st.name, st.rules); } }
                                        Btn { label: "Delete"; take: root.back-to == "style " + st.name; clicked => { root.ask("style " + st.name); } }
                                    }
                                    if root.asking == "style " + st.name: Ask { padding-left: 28px; question: "Delete this style?"; yes: "Delete style";
                                        no => { root.back(); } sure => { root.asking = ""; root.back-to = "new"; root.delete-style(st.name); } }
                                }
                                if root.my-styles.length < 6: Tap { height: 48px; gap: -4px; take: root.back-to == "new"; border-radius: 8px; background: self.down ? T.chiphover : self.hot ? T.chip : transparent;
                                    clicked => { root.edit-style("", ""); }
                                    HorizontalLayout { padding-left: 16px; padding-right: 16px; spacing: 10px;
                                        Text { text: "+"; width: 18px; horizontal-alignment: center; vertical-alignment: center; font-size: 19px; font-weight: 700; color: T.blue; }
                                        Text { text: "Create your own style"; font-size: 14px; font-weight: 700; color: T.blue; vertical-alignment: center; }
                                        Text { text: "Give it a name and say how it should sound."; font-size: 13px; color: T.sub; vertical-alignment: center; horizontal-stretch: 1; overflow: elide; }
                                    }
                                    Line { y: 0px; }
                                }
                                if root.my-styles.length >= 6: Rectangle { height: 48px;
                                    Text { x: 44px; text: "You have 6 styles of your own. That is the most Sondar keeps."; font-size: 13px; color: T.sub; }
                                    Line { y: 0px; }
                                }
                            }
                        }
                    }

                    // ------------------------------------------------ Dictionary
                    if root.page == 3: Page { title: "Dictionary"; note: "Words Sondar gets wrong, like names. Add them once and they are spelled right every time.";
                        Card { tight: true;
                            HorizontalLayout { spacing: 8px;
                                word := Field { height: 40px; hint: "Add a name, brand or product"; horizontal-stretch: 1; text <=> root.draft; entered => { root.add-word(); } edited => { root.word-msg = ""; } }
                                Btn { width: 96px; height: 40px; look: 1; enabled: root.draft != ""; label: "Add"; clicked => { root.add-word(); word.focus(); } }
                            }
                            if root.removed != "": HorizontalLayout { spacing: 12px;
                                Text { text: root.removed + " is removed."; min-width: 0px; font-size: 13px; color: T.sub; vertical-alignment: center; overflow: elide; }
                                VerticalLayout { alignment: center; Link { label: "Undo"; clicked => { root.undo-word(); word.focus(); } } }
                                Rectangle { horizontal-stretch: 1; }
                            }
                            if root.word-msg != "": Text { text: root.word-msg; font-size: 13px; font-weight: 600; color: T.bad; wrap: word-wrap; }
                            if root.word-note != "": Text { text: root.word-note; font-size: 13px; color: T.sub; wrap: word-wrap; }
                        }
                        Card { title: "Your words"; tight: true;
                            if root.words.length == 0: Text { text: "No words yet. Add the ones Sondar gets wrong."; font-size: 13px; color: T.sub; }
                            VerticalLayout { spacing: 9px;
                                for w[i] in root.words: HorizontalLayout { spacing: 12px; height: 30px;
                                    Text { text: w; font-size: 14px; font-weight: 600; color: T.ink; vertical-alignment: center; horizontal-stretch: 1; overflow: elide; }
                                    VerticalLayout { alignment: center; Btn { label: "Remove"; clicked => { word.focus(); root.remove-word(i); } } }
                                }
                            }
                        }
                    }

                    // ------------------------------------------------ Usage
                    if root.page == 5: Page { title: "Usage";
                        Card { title: "This week and this month"; tight: true;
                            Fact { name: "This week"; says: root.week + (root.saved == "" ? "" : ", " + root.saved); }
                            Fact { name: "This month"; says: root.month + " spoken"; }
                            Fact { name: "Groq today"; says: root.groq-left; }
                            Fact { name: "Deepgram credit"; says: root.balance; action: "Open"; act => { root.go("https://console.deepgram.com/"); } }
                        }
                    }

                    // ------------------------------------------------ Settings
                    if root.page == 4: Page { title: "Settings";
                        if root.damaged != "": Card { Text { text: root.damaged; font-size: 13px; font-weight: 600; color: T.bad; wrap: word-wrap; } }
                        if root.welcome: Card { title: root.speechmatics ? "Sondar now uses Deepgram" : "Welcome to Sondar";
                            if root.speechmatics: Text { text: "Your Speechmatics key is not used any more."; font-size: 14px; color: T.ink; wrap: word-wrap; }
                            Text { text: "1.  Get a Deepgram key, copy it, and press Paste below.\n2.  Press Ctrl + Win anywhere and talk.\n3.  Press them again. Your words are pasted where your cursor is.";
                                font-size: 14px; color: T.ink; wrap: word-wrap; line-height-factor: 1.2; }
                        }
                        Card { title: "Keys"; tight: true;
                            Text { text: "Sondar uses your own keys. They are saved only on this PC."; font-size: 12.5px; color: T.sub; wrap: word-wrap; }
                            KeyBox { name: "Deepgram"; needed: true; what: "Turns your voice into text. A new account gets free credit, enough for many hours of talking.";
                                saved: root.dg-saved; msg <=> root.dg-msg; ok: root.dg-ok; busy: root.dg-busy; draft <=> root.dg-draft;
                                replacing: root.replacing == "deepgram"; wait: root.checking; take: root.back-to == "deepgram"; replace(yes) => { if (yes) { root.replace("deepgram"); } else { root.back(); } }
                                save => { root.save-key("deepgram"); } get => { root.go("https://console.deepgram.com/signup"); } }
                            Line { }
                            KeyBox { name: "Groq"; what: "Cleans up what you say and writes every style. Free to get, and needed for Sondar to work well.";
                                saved: root.groq-saved; msg <=> root.groq-msg; ok: root.groq-ok; busy: root.groq-busy; draft <=> root.groq-draft;
                                replacing: root.replacing == "groq"; wait: root.checking; take: root.back-to == "groq"; replace(yes) => { if (yes) { root.replace("groq"); } else { root.back(); } }
                                save => { root.save-key("groq"); } get => { root.go("https://console.groq.com/keys"); } }
                        }
                        Card { title: "How Sondar behaves"; tight: true;
                            Switch { label: "Clean up what I say"; what: root.no-groq ? "Needs a Groq key. Until then your words go out exactly as heard." : "Ctrl + Win removes fillers and fixes mistakes. Off: your words go out exactly as heard. Styles always clean up.";
                                enabled: !root.no-groq; on: root.cleans; flipped(v) => { root.set-flag("cleanup", v); } }
                            Switch { label: "Only small letters"; what: "Everything is written in lower case, names and first words too.";
                                on: root.small-letters; flipped(v) => { root.set-flag("small_letters", v); } }
                            Switch { label: "Show words in the pill"; what: "Your words appear in the pill as you speak. Off: only the moving bars.";
                                on: root.pill-words; flipped(v) => { root.set-flag("pill_words", v); } }
                            Switch { label: "Only the main voice"; what: "When one person says most of the words, the others are left out. History shows what was left out.";
                                on: root.only-me; flipped(v) => { root.set-flag("my_voice_only", v); } }
                            Switch { label: "Start with Windows"; what: "Sondar waits quietly in the background, ready for Ctrl + Win.";
                                on: root.with-windows; flipped(v) => { root.set-flag("with windows", v); } }
                        }
                        if !T.solid: Card { title: "Look"; tight: true;      // without glass there is nothing to choose
                            Text { text: "How much of what is behind Sondar shows through"; font-size: 12.5px; color: T.sub; wrap: word-wrap; }
                            HorizontalLayout { spacing: 8px;
                                for g[i] in ["Clear", "Light", "Balanced", "Frosted"]: Pick { label: g; on: T.glass == i; clicked => { root.set-glass(i); } }
                                Rectangle { horizontal-stretch: 1; }
                            }
                            Text { text: "Light or dark follows Windows."; font-size: 11.5px; color: T.sub; }
                        }
                        Card { title: "Setup"; tight: true;
                            HorizontalLayout { spacing: 10px;
                                Text { text: "You speak"; width: 120px; font-size: 12px; color: T.sub; vertical-alignment: center; }
                                HorizontalLayout { spacing: 8px; horizontal-stretch: 1;
                                    Pick { label: "English"; on: root.speak == "en"; clicked => { root.set-text("speak", "en"); } }
                                    Pick { label: "Hinglish"; on: root.speak == "hinglish"; clicked => { root.set-text("speak", "hinglish"); } }
                                    Rectangle { horizontal-stretch: 1; }
                                }
                            }
                            HorizontalLayout { padding-left: 130px;
                                Text { font-size: 12px; color: T.sub; wrap: word-wrap;
                                    text: root.speak == "hinglish" ? "Hindi mixed with English, in English letters: kal subah milte hain." : "Written as English."; }
                            }
                            Fact { name: "Shortcut"; says: "Ctrl + Win"; }
                            Fact { name: "Microphone"; says: "Windows default"; action: "Sound settings"; act => { root.go("ms-settings:sound"); } }
                            Fact { name: "Clean-up"; says: root.no-groq ? "Off: no Groq key" : root.cleans ? "On" : "Off"; }
                        }
                        Card { title: "Where your words go"; tight: true;
                            HorizontalLayout { spacing: 16px;
                                Text { text: "Your voice goes to Deepgram, the text to Groq, and your Dictionary words can go along. History, keys and settings stay on this PC. No account, no tracking.";
                                    font-size: 12.5px; color: T.sub; wrap: word-wrap; vertical-alignment: center; horizontal-stretch: 1; }
                                VerticalLayout { alignment: center; Btn { label: "Privacy policy"; clicked => { root.go("https://github.com/utkarshalpha/sondar/blob/main/PRIVACY.md"); } } }
                            }
                        }
                        Card { title: "About"; tight: true;
                            HorizontalLayout { spacing: 10px;
                                VerticalLayout { alignment: center; horizontal-stretch: 1;
                                    Text { text: "Sondar " + root.version; font-size: 14px; font-weight: 700; color: T.ink; }
                                    Text { text: "Free and open source, MIT licence"; font-size: 12px; color: T.sub; } }
                                VerticalLayout { alignment: center; Btn { label: "All versions"; clicked => { root.go("https://github.com/utkarshalpha/sondar/releases"); } } }
                            }
                            HorizontalLayout { spacing: 16px;
                                Stat { number: root.running ? root.ram : "Off"; what: root.running ? "in the background, waiting for Ctrl + Win" : "in the background. Ctrl + Win does nothing until you start it"; }
                                Stat { number: root.own-ram; what: "this window, all given back when you close it"; }
                            }
                            Line { }
                            AboutRow { label: "Made by Utkarsh Tiwari"; action: "GitHub"; act => { root.go("https://github.com/utkarshalpha"); } }
                            AboutRow { label: "Something not working?"; action: "Report it"; act => { root.go("https://github.com/utkarshalpha/sondar/issues"); } }
                            AboutRow { label: "Share Sondar with a friend"; action: root.link-copied ? "Copied" : "Copy link"; act => { root.link-copied = root.copy-link(); } }
                            AboutRow { label: "Made with Slint and other open-source work"; action: "Licences"; act => { root.licences(); } }
                        }
                    }

                    if root.trouble != "": Rectangle { x: 16px; y: parent.height - self.height - 16px; width: parent.width - 32px; height: says.preferred-height + 24px;
                        border-radius: 10px; background: #A91F24;
                        says := Text { x: 16px; width: parent.width - 32px; text: root.trouble; font-size: 13px; font-weight: 600; color: #ffffff; wrap: word-wrap; }
                    }
                }
            }
        }
    }

    // ------------------------------------------------------------------ setup: install, update, remove

    export component Setup inherits Window {
        in property <image> logo;
        in property <image> big-logo;
        in property <string> version;
        // 0 install, 1 update, 2 the same version is there, 3 a newer one is there, 4 working, 5 it did not work,
        // 6 remove?, 7 removed
        in-out property <int> step;
        in property <string> found;             // the version that is there
        in property <string> problem;
        in property <string> folder;            // where your data is
        in property <bool> removing;
        in-out property <bool> with-windows: true;
        in-out property <bool> my-data;
        in property <bool> needs-key;           // there is no Deepgram key yet
        callback begin();
        callback open();
        callback leave();
        callback go(string);

        public function back() -> bool { return root.step == 4; } // it cannot be stopped half way
        // never the button that deletes: that one has to be meant
        public function enter() {
            if (root.step <= 1 || root.step == 5) { root.begin(); }
            else if (root.step == 2 || root.step == 3) { root.open(); }
            else if (root.step == 7) { root.leave(); }
        }

        background: transparent;
        default-font-family: "Segoe UI";
        Rectangle { background: T.base; }
        VerticalLayout {
            TitleBar { logo: root.logo; title: root.removing ? "Remove Sondar" : "Sondar setup"; can-max: false; }
            VerticalLayout { padding: 32px; padding-top: 16px; spacing: 16px;
                HorizontalLayout { spacing: 16px;
                    VerticalLayout { alignment: start; Image { source: root.big-logo; width: 48px; height: 48px; } }
                    VerticalLayout { spacing: 4px; horizontal-stretch: 1; alignment: start;
                        Text { font-size: 24px; font-weight: 700; color: T.ink; wrap: word-wrap;
                            text: root.step == 0 ? "Install Sondar"
                                : root.step == 1 ? "Update Sondar"
                                : root.step == 2 ? "Sondar is already here"
                                : root.step == 3 ? "A newer Sondar is already here"
                                : root.step == 4 ? (root.removing ? "Removing Sondar" : "Installing Sondar")
                                : root.step == 5 ? "That did not work"
                                : root.step == 6 ? "Remove Sondar?"
                                : "Sondar is removed"; }
                        Text { font-size: 14px; min-width: 0px; color: root.step == 5 ? T.bad : T.sub; wrap: word-wrap;
                            text: root.step == 0 ? "Press Ctrl + Win, talk, and press them again. Your words are pasted where your cursor is."
                                : root.step == 1 ? "You have version " + root.found + ". This is version " + root.version + ". Your history, words and settings stay." + (root.needs-key ? " It works with a Deepgram key." : "")
                                : root.step == 2 ? "Version " + root.version + " is installed. You can open it, or install it again to repair it."
                                : root.step == 3 ? "You have version " + root.found + ". This file is the older version " + root.version + "."
                                : root.step == 4 ? "One moment."
                                : root.step == 5 ? root.problem
                                : root.step == 6 ? "This removes the program and its shortcuts. It no longer starts with Windows."
                                : root.my-data ? "Your settings, keys, history and recordings are deleted too."
                                : "Your settings, keys, history and recordings are still in\n" + root.folder; }
                    }
                }
                Rectangle { vertical-stretch: 1; min-height: 0px;
                    if root.step <= 1: VerticalLayout { alignment: start; spacing: 16px;
                        Switch { label: "Start with Windows"; what: "It waits quietly in the background. You can change this later."; enter: false; on: root.with-windows; flipped(v) => { root.with-windows = v; } }
                        Text { text: (root.needs-key ? "You need a key from Deepgram, and Sondar shows you how to get one. " : "") + "Your voice goes to Deepgram, the text to Groq. Nothing goes to us."; font-size: 13px; color: T.sub; wrap: word-wrap; }
                        HorizontalLayout { alignment: start; Link { label: "Privacy policy"; clicked => { root.go("https://github.com/utkarshalpha/sondar/blob/main/PRIVACY.md"); } } }
                    }
                    // the bars from the pill: it can take a few seconds
                    if root.step == 4 && !T.calm: HorizontalLayout { alignment: start; padding-left: 64px; spacing: 4px; height: 24px;
                        for i in 5: VerticalLayout { alignment: center;
                            Rectangle { width: 4px; border-radius: 2px; background: T.blue; height: 6px + 16px * abs(sin(180deg * mod(animation-tick(), 1s) / 1s - i * 30deg)); } } }
                    if root.step == 6: VerticalLayout { alignment: start;
                        Switch { label: "Also delete my settings, keys, history and recordings"; what: "Meeting notes from version 1 go with them. This cannot be undone."; enter: false; on: root.my-data; flipped(v) => { root.my-data = v; } }
                    }
                }
                HorizontalLayout { alignment: end; spacing: 8px;
                    if root.step != 4: Btn { height: 32px; label: root.step == 2 || root.step == 3 || root.step == 5 || root.step == 7 ? "Close" : "Cancel"; look: root.step == 7 ? 1 : 0; clicked => { root.leave(); } }
                    if root.step == 2: Btn { height: 32px; label: "Install again"; clicked => { root.begin(); } }
                    if root.step == 2 || root.step == 3: Btn { height: 32px; label: "Open Sondar"; look: 1; clicked => { root.open(); } }
                    if root.step <= 1 || root.step == 5: Btn { height: 32px; label: root.step == 0 ? "Install" : root.step == 1 ? "Update" : "Try again"; look: 1; clicked => { root.begin(); } }
                    if root.step == 6: Btn { height: 32px; label: "Remove Sondar"; look: 2; clicked => { root.begin(); } }
                }
            }
        }
    }
}
