//! labwc `rc.xml` model — dependency-free parser for the Openbox-style
//! stacking-compositor config (core/theme/keyboard/mouse/applications/
//! windowRules/output sections) with typed accessors and validation.

use std::collections::BTreeMap;

// ---------- minimal XML tree ----------

/// One XML element: tag, attributes, children, and leading text.
#[derive(Debug, Clone, PartialEq)]
pub struct Elem {
    pub tag: String,
    pub attrs: BTreeMap<String, String>,
    pub children: Vec<Elem>,
    /// Direct text content (concatenated, trimmed).
    pub text: String,
    /// 1-based line number.
    pub line: usize,
}

impl Elem {
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.get(name).map(String::as_str)
    }
    /// First child with the given tag.
    pub fn child(&self, tag: &str) -> Option<&Elem> {
        self.children.iter().find(|c| c.tag == tag)
    }
    /// All children with the given tag.
    pub fn children_named<'a>(&'a self, tag: &'a str) -> impl Iterator<Item = &'a Elem> {
        self.children.iter().filter(move |c| c.tag == tag)
    }
    /// Text of the first child with the given tag.
    pub fn text_of(&self, tag: &str) -> Option<String> {
        self.child(tag).map(|c| c.text.trim().to_string())
    }
    /// All `<action name="..">` children as (name, param-map).
    pub fn actions(&self) -> Vec<Action> {
        self.children
            .iter()
            .filter(|c| c.tag == "action")
            .map(|c| Action {
                name: c.attr("name").unwrap_or("").to_string(),
                params: c
                    .children
                    .iter()
                    .map(|p| (p.tag.clone(), p.text.trim().to_string()))
                    .collect::<BTreeMap<_, _>>(),
                line: c.line,
            })
            .collect()
    }
}

/// A parsed `<action>` element.
#[derive(Debug, Clone, PartialEq)]
pub struct Action {
    pub name: String,
    /// Parameter elements: `<command>` → "foot", `<center>` → "yes"…
    pub params: BTreeMap<String, String>,
    pub line: usize,
}

impl Action {
    pub fn param(&self, name: &str) -> Option<&str> {
        self.params.get(name).map(String::as_str)
    }
}

/// Parse error.
#[derive(Debug, Clone, PartialEq)]
pub enum XmlError {
    UnexpectedEof {
        line: usize,
    },
    MismatchedTag {
        expected: String,
        got: String,
        line: usize,
    },
    BadAttr {
        line: usize,
    },
}

/// Parse a whole rc.xml document, returning the root element.
pub fn parse_xml(text: &str) -> Result<Elem, XmlError> {
    let mut p = Parser {
        s: text.as_bytes(),
        pos: 0,
        line: 1,
    };
    p.skip_misc();
    p.element()
}

struct Parser<'a> {
    s: &'a [u8],
    pos: usize,
    line: usize,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<u8> {
        self.s.get(self.pos).copied()
    }

    fn bump(&mut self) -> Option<u8> {
        let b = self.peek()?;
        self.pos += 1;
        if b == b'\n' {
            self.line += 1;
        }
        Some(b)
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            self.bump();
        }
    }

    /// Skip whitespace, comments `<!-- -->`, and `<?…?>` PIs.
    fn skip_misc(&mut self) {
        loop {
            self.skip_ws();
            if self.s[self.pos..].starts_with(b"<!--") {
                self.pos += 4;
                while self.pos + 3 <= self.s.len() && !self.s[self.pos..].starts_with(b"-->") {
                    self.bump();
                }
                self.pos = (self.pos + 3).min(self.s.len());
                continue;
            }
            if self.s[self.pos..].starts_with(b"<?") {
                while self.pos < self.s.len() && self.peek() != Some(b'>') {
                    self.bump();
                }
                self.bump();
                continue;
            }
            break;
        }
    }

    fn name(&mut self) -> String {
        let start = self.pos;
        while let Some(c) = self.peek() {
            if c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b':' | b'.') {
                self.pos += 1;
            } else {
                break;
            }
        }
        String::from_utf8_lossy(&self.s[start..self.pos]).into_owned()
    }

    fn quoted(&mut self) -> Result<String, XmlError> {
        let line = self.line;
        let quote = match self.peek() {
            Some(q @ (b'"' | b'\'')) => q,
            _ => return Err(XmlError::BadAttr { line }),
        };
        self.bump();
        let start = self.pos;
        while let Some(c) = self.peek() {
            if c == quote {
                let v = String::from_utf8_lossy(&self.s[start..self.pos]).into_owned();
                self.bump();
                return Ok(v);
            }
            self.bump();
        }
        Err(XmlError::UnexpectedEof { line })
    }

    fn element(&mut self) -> Result<Elem, XmlError> {
        let line = self.line;
        if self.peek() != Some(b'<') {
            return Err(XmlError::BadAttr { line });
        }
        self.bump();
        if self.peek() == Some(b'/') {
            return Err(XmlError::MismatchedTag {
                expected: String::new(),
                got: String::new(),
                line,
            });
        }
        self.skip_ws();
        let tag = self.name();
        let mut attrs = BTreeMap::new();
        let mut children = Vec::new();
        let mut text = String::new();
        loop {
            self.skip_ws();
            match self.peek() {
                Some(b'/') => {
                    self.bump();
                    if self.peek() == Some(b'>') {
                        self.bump();
                        return Ok(Elem {
                            tag,
                            attrs,
                            children,
                            text: text.trim().to_string(),
                            line,
                        });
                    }
                    return Err(XmlError::BadAttr { line: self.line });
                }
                Some(b'>') => {
                    self.bump();
                    // content until matching close tag
                    let mut depth_text_start = self.pos;
                    loop {
                        match self.peek() {
                            None => return Err(XmlError::UnexpectedEof { line }),
                            Some(b'<') => {
                                // lookahead: comment?
                                if self.s[self.pos..].starts_with(b"<!--") {
                                    let seg = &self.s[depth_text_start..self.pos];
                                    text.push_str(&String::from_utf8_lossy(seg));
                                    self.pos += 4;
                                    while self.pos + 3 <= self.s.len()
                                        && !self.s[self.pos..].starts_with(b"-->")
                                    {
                                        self.bump();
                                    }
                                    self.pos = (self.pos + 3).min(self.s.len());
                                    depth_text_start = self.pos;
                                    continue;
                                }
                                if self.s[self.pos..].starts_with(b"</") {
                                    let seg = &self.s[depth_text_start..self.pos];
                                    text.push_str(&String::from_utf8_lossy(seg));
                                    // consume close tag
                                    self.bump();
                                    self.bump();
                                    self.skip_ws();
                                    let close = self.name();
                                    self.skip_ws();
                                    if self.peek() == Some(b'>') {
                                        self.bump();
                                    }
                                    if close != tag {
                                        return Err(XmlError::MismatchedTag {
                                            expected: tag,
                                            got: close,
                                            line: self.line,
                                        });
                                    }
                                    return Ok(Elem {
                                        tag,
                                        attrs,
                                        children,
                                        text: text.trim().to_string(),
                                        line,
                                    });
                                }
                                // child element
                                let seg = &self.s[depth_text_start..self.pos];
                                text.push_str(&String::from_utf8_lossy(seg));
                                children.push(self.element()?);
                                depth_text_start = self.pos;
                            }
                            Some(_) => {
                                self.bump();
                            }
                        }
                    }
                }
                Some(_) => {
                    let aname = self.name();
                    self.skip_ws();
                    if self.peek() == Some(b'=') {
                        self.bump();
                        self.skip_ws();
                        let v = self.quoted()?;
                        attrs.insert(aname, v);
                    } else {
                        attrs.insert(aname, String::new());
                    }
                }
                None => return Err(XmlError::UnexpectedEof { line }),
            }
        }
    }
}

// ---------- labwc rc.xml model ----------

/// Parsed labwc config.
#[derive(Debug, Clone, Default)]
pub struct LabwcConfig {
    pub core: CoreOpts,
    pub theme: ThemeOpts,
    pub keyboard: KeyboardOpts,
    pub mouse: MouseOpts,
    pub applications: Vec<ApplicationRule>,
    pub window_rules: Vec<WindowRule>,
    pub outputs: Vec<OutputRule>,
}

/// `<core>` options.
#[derive(Debug, Clone, Default)]
pub struct CoreOpts {
    pub decoration: Option<String>, // server|client|none
    pub gap: Option<i32>,
    pub border_width: Option<i32>,
    pub snap_gap: Option<bool>,
    pub focus_follows_mouse: Option<bool>,
    pub allow_tearing: Option<bool>,
    pub render_ahead_of_time: Option<u32>,
    pub extra: BTreeMap<String, String>,
}

/// `<theme>` options.
#[derive(Debug, Clone, Default)]
pub struct ThemeOpts {
    pub name: Option<String>,
    pub title_layout: Option<String>,
    pub font: Option<String>,
    pub extra: BTreeMap<String, String>,
}

/// `<keyboard>` options + keybinds.
#[derive(Debug, Clone, Default)]
pub struct KeyboardOpts {
    /// `<default/>` marker present.
    pub has_default: bool,
    pub keybinds: Vec<Keybind>,
    pub extra: BTreeMap<String, String>,
}

/// `<mouse>` options + mousebinds.
#[derive(Debug, Clone, Default)]
pub struct MouseOpts {
    pub has_default: bool,
    pub mousebinds: Vec<Keybind>,
    pub extra: BTreeMap<String, String>,
}

/// `<keybind key="…">` or `<mousebind button="…">` block.
#[derive(Debug, Clone)]
pub struct Keybind {
    /// `key` attr (keyboard) or `button` attr (mouse).
    pub combo: String,
    pub actions: Vec<Action>,
    pub line: usize,
}

/// `<applications><application>` rule.
#[derive(Debug, Clone, Default)]
pub struct ApplicationRule {
    /// `identifier` attr (labwc) — unique rule id.
    pub identifier: Option<String>,
    /// Match criteria.
    pub name: Option<String>,
    pub class: Option<String>,
    pub title: Option<String>,
    pub role: Option<String>,
    pub type_: Option<String>,
    pub desktop: Option<String>,
    /// Properties.
    pub maximized: Option<bool>,
    pub minimized: Option<bool>,
    pub fullscreen: Option<bool>,
    pub skip_taskbar: Option<bool>,
    pub skip_pager: Option<bool>,
    pub position: Option<(i32, i32)>,
    pub size: Option<(i32, i32)>,
    pub opacity: Option<f64>,
    pub actions: Vec<Action>,
    pub line: usize,
}

/// `<windowRules><windowRule>` entry.
#[derive(Debug, Clone, Default)]
pub struct WindowRule {
    pub identifier: Option<String>,
    /// `match` attr or match criteria children.
    pub match_: Option<String>,
    pub actions: Vec<Action>,
    pub line: usize,
}

/// `<output>` monitor override.
#[derive(Debug, Clone, Default)]
pub struct OutputRule {
    pub name: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub refresh_rate: Option<f64>,
    pub x: Option<i32>,
    pub y: Option<i32>,
    pub scale: Option<f64>,
    pub transform: Option<String>,
    pub line: usize,
}

fn yes_no(s: Option<&str>) -> Option<bool> {
    s.map(|v| {
        matches!(
            v.trim().to_lowercase().as_str(),
            "yes" | "true" | "1" | "on"
        )
    })
}

fn int_pair(e: &Elem, wtag: &str, htag: &str) -> Option<(i32, i32)> {
    let w = e.text_of(wtag)?.parse().ok()?;
    let h = e.text_of(htag)?.parse().ok()?;
    Some((w, h))
}

/// Parse an rc.xml string into the typed model.
pub fn parse_config(text: &str) -> Result<LabwcConfig, XmlError> {
    let root = parse_xml(text)?;
    let mut cfg = LabwcConfig::default();
    for sec in &root.children {
        match sec.tag.as_str() {
            "core" => {
                cfg.core.decoration = sec.text_of("decoration");
                cfg.core.gap = sec.text_of("gap").and_then(|v| v.parse().ok());
                cfg.core.border_width = sec.text_of("border").and_then(|v| v.parse().ok());
                cfg.core.snap_gap = yes_no(sec.text_of("snap_gap").as_deref());
                cfg.core.focus_follows_mouse = yes_no(sec.text_of("focus_follow_mouse").as_deref());
                cfg.core.allow_tearing = yes_no(sec.text_of("allow_tearing").as_deref());
                cfg.core.render_ahead_of_time = sec
                    .text_of("render_ahead_of_time")
                    .and_then(|v| v.parse().ok());
                for c in &sec.children {
                    if !matches!(
                        c.tag.as_str(),
                        "decoration"
                            | "gap"
                            | "border"
                            | "snap_gap"
                            | "focus_follow_mouse"
                            | "allow_tearing"
                            | "render_ahead_of_time"
                    ) {
                        cfg.core
                            .extra
                            .insert(c.tag.clone(), c.text.trim().to_string());
                    }
                }
            }
            "theme" => {
                cfg.theme.name = sec.text_of("name");
                cfg.theme.title_layout = sec.text_of("titleLayout");
                cfg.theme.font = sec.text_of("font");
            }
            "keyboard" => {
                cfg.keyboard.has_default = sec.child("default").is_some();
                for kb in sec.children_named("keybind") {
                    cfg.keyboard.keybinds.push(Keybind {
                        combo: kb.attr("key").unwrap_or("").to_string(),
                        actions: kb.actions(),
                        line: kb.line,
                    });
                }
            }
            "mouse" => {
                cfg.mouse.has_default = sec.child("default").is_some();
                for mb in sec.children_named("mousebind") {
                    cfg.mouse.mousebinds.push(Keybind {
                        combo: mb.attr("button").unwrap_or("").to_string(),
                        actions: mb.actions(),
                        line: mb.line,
                    });
                }
            }
            "applications" => {
                for app in sec.children_named("application") {
                    cfg.applications.push(ApplicationRule {
                        identifier: app.attr("identifier").map(str::to_string),
                        name: app.text_of("name"),
                        class: app.text_of("class"),
                        title: app.text_of("title"),
                        role: app.text_of("role"),
                        type_: app.text_of("type"),
                        desktop: app.text_of("desktop"),
                        maximized: yes_no(app.text_of("maximized").as_deref()),
                        minimized: yes_no(app.text_of("minimized").as_deref()),
                        fullscreen: yes_no(app.text_of("fullscreen").as_deref()),
                        skip_taskbar: yes_no(app.text_of("skipTaskbar").as_deref()),
                        skip_pager: yes_no(app.text_of("skipPager").as_deref()),
                        position: app.child("position").and_then(|p| int_pair(p, "x", "y")),
                        size: app
                            .child("size")
                            .and_then(|s| int_pair(s, "width", "height")),
                        opacity: app.text_of("opacity").and_then(|v| v.parse().ok()),
                        actions: app.actions(),
                        line: app.line,
                    });
                }
            }
            "windowRules" => {
                for wr in sec.children_named("windowRule") {
                    cfg.window_rules.push(WindowRule {
                        identifier: wr.attr("identifier").map(str::to_string),
                        match_: wr.attr("match").map(str::to_string),
                        actions: wr.actions(),
                        line: wr.line,
                    });
                }
            }
            "output" => {
                cfg.outputs.push(OutputRule {
                    name: sec.attr("name").unwrap_or("").to_string(),
                    width: sec.text_of("width").and_then(|v| v.parse().ok()),
                    height: sec.text_of("height").and_then(|v| v.parse().ok()),
                    refresh_rate: sec
                        .text_of("refresh_rate")
                        .or_else(|| sec.text_of("refresh"))
                        .and_then(|v| v.parse().ok()),
                    x: sec.text_of("x").and_then(|v| v.parse().ok()),
                    y: sec.text_of("y").and_then(|v| v.parse().ok()),
                    scale: sec.text_of("scale").and_then(|v| v.parse().ok()),
                    transform: sec.text_of("transform"),
                    line: sec.line,
                });
            }
            _ => {}
        }
    }
    Ok(cfg)
}

// ---------- validation ----------

/// Known labwc action names (subset of the real list).
pub const KNOWN_ACTIONS: &[&str] = &[
    "Execute",
    "ExecuteShellCommand",
    "ShowMenu",
    "NextWindow",
    "PrevWindow",
    "NextWorkspace",
    "PrevWorkspace",
    "GotoWorkspace",
    "MoveToWorkspace",
    "ToggleMaximized",
    "ToggleFullscreen",
    "ToggleFloating",
    "Close",
    "Kill",
    "Minimize",
    "ToggleAlwaysOnTop",
    "Move",
    "Resize",
    "Center",
    "Iconify",
    "Activate",
    "Raise",
    "Lower",
    "SwapNext",
    "SwapPrev",
    "MoveToOutput",
    "ToggleSticky",
    "Reconfigure",
    "Exit",
];

/// Validation issue.
#[derive(Debug, Clone, PartialEq)]
pub enum ConfigIssue {
    /// Action name not recognized by labwc.
    UnknownAction { line: usize, name: String },
    /// Keybind missing `key` attribute or has no actions.
    EmptyKeybind { line: usize },
    /// Window rule with no identifier and no match.
    UnmatchedWindowRule { line: usize },
    /// Output with zero/invalid mode.
    BadOutputMode { name: String },
    /// core.gap negative or excessive.
    BadGap(i32),
}

/// Collect all issues in a parsed config.
pub fn validate(cfg: &LabwcConfig) -> Vec<ConfigIssue> {
    let mut issues = Vec::new();
    for kb in cfg
        .keyboard
        .keybinds
        .iter()
        .chain(cfg.mouse.mousebinds.iter())
    {
        if kb.combo.is_empty() || kb.actions.is_empty() {
            issues.push(ConfigIssue::EmptyKeybind { line: kb.line });
        }
        for a in &kb.actions {
            if !KNOWN_ACTIONS.contains(&a.name.as_str()) {
                issues.push(ConfigIssue::UnknownAction {
                    line: a.line,
                    name: a.name.clone(),
                });
            }
        }
    }
    for wr in &cfg.window_rules {
        if wr.identifier.is_none() && wr.match_.is_none() {
            issues.push(ConfigIssue::UnmatchedWindowRule { line: wr.line });
        }
    }
    for out in &cfg.outputs {
        if let (Some(w), Some(h)) = (out.width, out.height) {
            if w == 0 || h == 0 {
                issues.push(ConfigIssue::BadOutputMode {
                    name: out.name.clone(),
                });
            }
        }
    }
    if let Some(g) = cfg.core.gap {
        if !(-100..=500).contains(&g) {
            issues.push(ConfigIssue::BadGap(g));
        }
    }
    issues
}

/// Find keybinds matching a key combo string.
pub fn keybinds_for<'a>(cfg: &'a LabwcConfig, combo: &str) -> Vec<&'a Keybind> {
    cfg.keyboard
        .keybinds
        .iter()
        .filter(|k| k.combo == combo)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const RC: &str = r#"<?xml version="1.0"?>
<!-- labwc config -->
<labwc_config>
  <core>
    <decoration>server</decoration>
    <gap>8</gap>
    <border>1</border>
    <focus_follow_mouse>no</focus_follow_mouse>
  </core>
  <theme>
    <name>sigmaos-dark</name>
    <titleLayout>ST</titleLayout>
  </theme>
  <keyboard>
    <default/>
    <keybind key="Mod4 + Return">
      <action name="Execute"><command>foot</command></action>
    </keybind>
    <keybind key="Mod4 + q">
      <action name="Close"/>
      <action name="ToggleFloating"/>
    </keybind>
  </keyboard>
  <mouse>
    <default/>
    <mousebind button="Mod4 + BTN_LEFT">
      <action name="Move"><resize>0</resize></action>
    </mousebind>
  </mouse>
  <applications>
    <application identifier="app-1">
      <class>Alacritty</class>
      <maximized>yes</maximized>
      <position><x>0</x><y>0</y></position>
      <size><width>800</width><height>600</height></size>
    </application>
    <application identifier="app-2">
      <name>pavucontrol</name>
      <type>utility</type>
      <skipTaskbar>yes</skipTaskbar>
    </application>
  </applications>
  <windowRules>
    <windowRule identifier="wr-1">
      <action name="Center"><center>yes</center></action>
    </windowRule>
  </windowRules>
  <output name="HDMI-A-1">
    <width>1920</width>
    <height>1080</height>
    <refresh_rate>60.00</refresh_rate>
    <x>0</x><y>0</y>
    <scale>1.5</scale>
  </output>
</labwc_config>
"#;

    #[test]
    fn parses_sections() {
        let cfg = parse_config(RC).unwrap();
        assert_eq!(cfg.core.gap, Some(8));
        assert_eq!(cfg.core.decoration.as_deref(), Some("server"));
        assert_eq!(cfg.theme.name.as_deref(), Some("sigmaos-dark"));
        assert!(cfg.keyboard.has_default);
        assert_eq!(cfg.keyboard.keybinds.len(), 2);
        assert_eq!(cfg.mouse.mousebinds.len(), 1);
        assert_eq!(cfg.applications.len(), 2);
        assert_eq!(cfg.window_rules.len(), 1);
        assert_eq!(cfg.outputs.len(), 1);
    }

    #[test]
    fn keybind_actions() {
        let cfg = parse_config(RC).unwrap();
        let kb = &cfg.keyboard.keybinds[0];
        assert_eq!(kb.combo, "Mod4 + Return");
        assert_eq!(kb.actions.len(), 1);
        assert_eq!(kb.actions[0].name, "Execute");
        assert_eq!(kb.actions[0].param("command"), Some("foot"));
        let kb2 = &cfg.keyboard.keybinds[1];
        assert_eq!(kb2.actions.len(), 2);
        assert!(keybinds_for(&cfg, "Mod4 + q").len() == 1);
    }

    #[test]
    fn application_rule_fields() {
        let cfg = parse_config(RC).unwrap();
        let a = &cfg.applications[0];
        assert_eq!(a.class.as_deref(), Some("Alacritty"));
        assert_eq!(a.maximized, Some(true));
        assert_eq!(a.position, Some((0, 0)));
        assert_eq!(a.size, Some((800, 600)));
        let b = &cfg.applications[1];
        assert_eq!(b.name.as_deref(), Some("pavucontrol"));
        assert_eq!(b.type_.as_deref(), Some("utility"));
        assert_eq!(b.skip_taskbar, Some(true));
    }

    #[test]
    fn output_rule() {
        let cfg = parse_config(RC).unwrap();
        let o = &cfg.outputs[0];
        assert_eq!(o.name, "HDMI-A-1");
        assert_eq!(o.width, Some(1920));
        assert_eq!(o.refresh_rate, Some(60.0));
        assert_eq!(o.scale, Some(1.5));
    }

    #[test]
    fn validation() {
        let cfg = parse_config(RC).unwrap();
        assert!(validate(&cfg).is_empty());
        let bad = parse_config(
            r#"<labwc_config><keyboard>
            <keybind key="X"><action name="Bogus"/></keybind>
            <keybind></keybind>
            </keyboard>
            <windowRules><windowRule/></windowRules>
            <output name="DP-1"><width>0</width><height>0</height></output>
            </labwc_config>"#,
        )
        .unwrap();
        let issues = validate(&bad);
        assert!(issues
            .iter()
            .any(|i| matches!(i, ConfigIssue::UnknownAction { .. })));
        assert!(issues
            .iter()
            .any(|i| matches!(i, ConfigIssue::EmptyKeybind { .. })));
        assert!(issues
            .iter()
            .any(|i| matches!(i, ConfigIssue::UnmatchedWindowRule { .. })));
        assert!(issues
            .iter()
            .any(|i| matches!(i, ConfigIssue::BadOutputMode { .. })));
    }

    #[test]
    fn xml_errors() {
        assert!(parse_xml("<a><b></a></b>").is_err());
        assert!(parse_xml("<a>").is_err());
        assert!(parse_xml("not xml").is_err());
        // self-closing and comments ok
        let e = parse_xml("<!-- c --><a x='1'><b/></a>").unwrap();
        assert_eq!(e.tag, "a");
        assert_eq!(e.attr("x"), Some("1"));
        assert_eq!(e.children[0].tag, "b");
    }
}
