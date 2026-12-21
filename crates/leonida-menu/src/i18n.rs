//! Simplified Chinese for the menu — this fork's patch; upstream has none.
//!
//! Everything the model builds stays in English. [`localize`] turns a
//! finished [`View`] into Chinese just before it is painted, from the table
//! in `zh_cn.rs`. Text the table does not know is shown as it is, so a string
//! upstream adds or rewords falls back to English instead of conflicting.
//!
//! Keys are the English source literals. A key with `{…}` placeholders is a
//! template: it matches the formatted text, and the captured values are put
//! into the Chinese by placeholder name (or by position for `{}`), so the
//! Chinese may order them differently.

mod zh_cn;

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use crate::model::{Right, Row, SearchView, TabView, View};

/// How many formatted strings to remember before starting over.
const MEMO_LIMIT: usize = 4096;

/// A placeholder: `{name…}` or the n-th bare `{}` / `{:…}`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hole {
    Named(&'static str),
    Nth(usize),
}

/// A string split at its placeholders: `lits.len() == holes.len() + 1`.
#[derive(Debug)]
struct Pattern {
    lits: Vec<String>,
    holes: Vec<Hole>,
}

struct Template {
    en: Pattern,
    zh: Pattern,
}

struct Table {
    exact: HashMap<String, String>,
    statics: HashMap<&'static str, &'static str>,
    reverse: HashMap<&'static str, &'static str>,
    /// Most literal text first, so the most specific template wins.
    templates: Vec<Template>,
}

fn parse(s: &'static str) -> Pattern {
    let mut lits = vec![String::new()];
    let mut holes = Vec::new();
    let mut nth = 0;
    let mut rest = s;
    while let Some(c) = rest.chars().next() {
        let last = lits.len() - 1;
        if let Some(r) = rest.strip_prefix("{{") {
            lits[last].push('{');
            rest = r;
        } else if let Some(r) = rest.strip_prefix("}}") {
            lits[last].push('}');
            rest = r;
        } else if c == '{'
            && let Some(end) = rest.find('}')
        {
            let name = rest[1..end].split(':').next().unwrap_or("");
            holes.push(if name.is_empty() {
                nth += 1;
                Hole::Nth(nth - 1)
            } else {
                Hole::Named(name)
            });
            lits.push(String::new());
            rest = &rest[end + 1..];
        } else {
            lits[last].push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    Pattern { lits, holes }
}

fn literal_len(p: &Pattern) -> usize {
    p.lits.iter().map(String::len).sum()
}

fn table() -> &'static Table {
    static TABLE: OnceLock<Table> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut exact = HashMap::new();
        let mut statics = HashMap::new();
        let mut reverse = HashMap::new();
        let mut templates = Vec::new();
        for &(en_src, zh_src) in zh_cn::ENTRIES {
            let (en, zh) = (parse(en_src), parse(zh_src));
            if en.holes.is_empty() {
                if !en_src.contains(['{', '}']) {
                    statics.entry(en_src).or_insert(zh_src);
                    reverse.entry(zh_src).or_insert(en_src);
                }
                exact
                    .entry(en.lits.concat())
                    .or_insert_with(|| zh.lits.concat());
            } else if en
                .lits
                .iter()
                .any(|l| l.bytes().any(|b| b.is_ascii_alphabetic()))
            {
                templates.push(Template { en, zh });
            }
        }
        templates.sort_by_key(|t| std::cmp::Reverse(literal_len(&t.en)));
        Table {
            exact,
            statics,
            reverse,
            templates,
        }
    })
}

/// The values `pattern` captures from `text`, if it matches.
fn capture<'t>(pattern: &Pattern, text: &'t str) -> Option<Vec<&'t str>> {
    let (first, last) = (pattern.lits.first()?, pattern.lits.last()?);
    let mut rest = text
        .strip_prefix(first.as_str())?
        .strip_suffix(last.as_str())?;
    let mut caps = Vec::with_capacity(pattern.holes.len());
    for lit in &pattern.lits[1..pattern.lits.len() - 1] {
        let at = rest.find(lit.as_str())?;
        caps.push(&rest[..at]);
        rest = &rest[at + lit.len()..];
    }
    caps.push(rest);
    Some(caps)
}

/// Where in the English placeholders the Chinese placeholder `hole` is.
fn source_index(en: &[Hole], hole: Hole) -> Option<usize> {
    match hole {
        Hole::Named(_) => en.iter().position(|&h| h == hole),
        Hole::Nth(n) => en
            .iter()
            .enumerate()
            .filter(|(_, h)| matches!(h, Hole::Nth(_)))
            .nth(n)
            .map(|(i, _)| i),
    }
}

/// `template`'s Chinese with the values `caps` captured from its English,
/// each value translated in turn (`depth` more levels) when the table knows it.
fn fill(template: &Template, caps: &[&str], depth: usize) -> String {
    let mut out = String::new();
    for (i, lit) in template.zh.lits.iter().enumerate() {
        out.push_str(lit);
        let Some(&hole) = template.zh.holes.get(i) else {
            continue;
        };
        if let Some(value) = source_index(&template.en.holes, hole).and_then(|at| caps.get(at)) {
            match translate_at(value, depth) {
                Some(zh) => out.push_str(&zh),
                None => out.push_str(value),
            }
        }
    }
    out
}

/// How deep a reason may sit inside other messages and still be translated
/// (`Money not added: Not in this executable: {why}.`).
const NESTING: usize = 3;

fn translate_at(text: &str, depth: usize) -> Option<String> {
    let t = table();
    if let Some(zh) = t.exact.get(text) {
        return Some(zh.clone());
    }
    if depth == 0 || !text.bytes().any(|b| b.is_ascii_alphabetic()) {
        return None;
    }
    t.templates
        .iter()
        .find_map(|tpl| capture(&tpl.en, text).map(|caps| fill(tpl, &caps, depth - 1)))
}

fn translate(text: &str) -> Option<String> {
    translate_at(text, NESTING)
}

/// The counter `{shown} of {total}` as `{shown} / {total}`; other counters as
/// the table has them. Not a table template: ` of ` alone would match any
/// English sentence the table does not know.
fn counter(text: &str) -> String {
    if let Some((a, b)) = text.split_once(" of ")
        && !a.is_empty()
        && !b.is_empty()
        && a.bytes().all(|c| c.is_ascii_digit())
        && b.bytes().all(|c| c.is_ascii_digit())
    {
        return format!("{a} / {b}");
    }
    // `{total} {noun}` on a searchable page: "243 models".
    if let Some((n, noun)) = text.split_once(' ')
        && !n.is_empty()
        && n.bytes().all(|c| c.is_ascii_digit())
        && let Some(zh) = table().statics.get(noun)
    {
        return format!("{n} 个{zh}");
    }
    owned(text)
}

/// `text` in Chinese, or as it is when the table does not know it.
pub fn tr(text: &str) -> Cow<'_, str> {
    if !text.bytes().any(|b| b.is_ascii_alphabetic()) {
        return Cow::Borrowed(text);
    }
    static MEMO: OnceLock<Mutex<HashMap<String, Option<String>>>> = OnceLock::new();
    let memo = MEMO.get_or_init(Default::default);
    if let Ok(m) = memo.lock()
        && let Some(hit) = m.get(text)
    {
        return hit.clone().map_or(Cow::Borrowed(text), Cow::Owned);
    }
    let zh = translate(text);
    if let Ok(mut m) = memo.lock() {
        if m.len() >= MEMO_LIMIT {
            m.clear();
        }
        m.insert(text.to_owned(), zh.clone());
    }
    zh.map_or(Cow::Borrowed(text), Cow::Owned)
}

/// `text` in Chinese when it is a plain table entry, else as it is.
pub fn tr_static(text: &'static str) -> &'static str {
    table().statics.get(text).copied().unwrap_or(text)
}

/// The English a Chinese table entry came from (for code that matches on
/// English names, like the tab icons); `text` itself when it is not one.
pub fn original(text: &str) -> &str {
    table().reverse.get(text).copied().unwrap_or(text)
}

/// `opts` translated, made `'static` once per distinct option list.
fn tr_opts(opts: &'static [&'static str]) -> &'static [&'static str] {
    static LISTS: OnceLock<Mutex<HashMap<usize, &'static [&'static str]>>> = OnceLock::new();
    let lists = LISTS.get_or_init(Default::default);
    let Ok(mut lists) = lists.lock() else {
        return opts;
    };
    lists.entry(opts.as_ptr() as usize).or_insert_with(|| {
        let zh: Vec<&'static str> = opts.iter().map(|o| tr_static(o)).collect();
        Box::leak(zh.into_boxed_slice())
    })
}

fn owned(text: &str) -> String {
    tr(text).into_owned()
}

fn right(r: &Right) -> Right {
    match r {
        Right::Value(v) => Right::Value(owned(v)),
        Right::Slider { frac, ticks, text } => Right::Slider {
            frac: *frac,
            ticks: *ticks,
            text: owned(text),
        },
        Right::Segment { opts, index } => Right::Segment {
            opts: tr_opts(opts),
            index: *index,
        },
        other => other.clone(),
    }
}

fn row(r: &Row) -> Row {
    let label = owned(&r.label);
    // Search highlights are byte ranges of the English label.
    let match_ranges = if label == r.label {
        r.match_ranges.clone()
    } else {
        Vec::new()
    };
    Row {
        label,
        right: right(&r.right),
        chip: r.chip.as_deref().map(owned),
        match_ranges,
        ..r.clone()
    }
}

fn search(s: &SearchView) -> SearchView {
    SearchView {
        noun: tr_static(s.noun),
        ..s.clone()
    }
}

fn tab(t: &TabView) -> TabView {
    TabView {
        name: tr_static(t.name),
        ..t.clone()
    }
}

/// `view` with its text in Chinese. Vehicle, weapon and character names are
/// not in the table and stay English; the preview's file key is untouched.
pub fn localize(view: &View) -> View {
    View {
        caption: owned(&view.caption),
        crumb: view.crumb.as_deref().map(owned),
        counter: counter(&view.counter),
        rows: view.rows.iter().map(row).collect(),
        footer: owned(&view.footer),
        search: view.search.as_ref().map(search),
        tabs: view.tabs.iter().map(tab).collect(),
        ..view.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_named_positional_and_escaped_placeholders() {
        let p = parse("a {name} b {:.1} {{c}}");
        assert_eq!(p.lits, ["a ", " b ", " {c}"]);
        assert_eq!(p.holes, [Hole::Named("name"), Hole::Nth(0)]);
    }

    #[test]
    fn template_values_follow_the_chinese_order() {
        let tpl = Template {
            en: parse("No {noun} matches \"{inner}\""),
            zh: parse("没有匹配“{inner}”的{noun}"),
        };
        let caps = capture(&tpl.en, "No model matches \"adder\"").unwrap();
        assert_eq!(fill(&tpl, &caps, 0), "没有匹配“adder”的model");
    }

    #[test]
    fn positional_values_keep_their_order() {
        let tpl = Template {
            en: parse("({:.1}, {:.1})"),
            zh: parse("坐标 ({:.1}, {:.1})"),
        };
        let caps = capture(&tpl.en, "(1.0, 2.5)").unwrap();
        assert_eq!(fill(&tpl, &caps, 0), "坐标 (1.0, 2.5)");
    }

    #[test]
    fn captured_words_in_the_table_are_translated_too() {
        let tpl = Template {
            en: parse("Tab: {name}"),
            zh: parse("页签：{name}"),
        };
        let caps = capture(&tpl.en, "Tab: Settings").unwrap();
        assert_eq!(
            fill(&tpl, &caps, 1),
            format!("页签：{}", tr_static("Settings"))
        );
    }

    #[test]
    fn nested_messages_are_translated_through_every_level() {
        let tpl = Template {
            en: parse("Outer: {why}"),
            zh: parse("外层：{why}"),
        };
        let inner = "Not yet: the executable has not been checked.";
        let text = format!("Outer: {inner}");
        let caps = capture(&tpl.en, &text).unwrap();
        assert_eq!(fill(&tpl, &caps, NESTING), format!("外层：{}", tr(inner)));
        assert_ne!(tr(inner), inner);
    }

    #[test]
    fn counters_read_as_a_fraction_and_sentences_with_of_are_left_alone() {
        assert_eq!(counter("12 of 300"), "12 / 300");
        assert_eq!(counter("Out of range"), "Out of range");
        assert_eq!(counter("3 / 9"), "3 / 9");
        assert_eq!(
            counter("243 models"),
            format!("243 个{}", tr_static("models"))
        );
        assert_eq!(counter("243 gizmos"), "243 gizmos");
    }

    #[test]
    fn sentences_built_from_pieces_have_whole_templates() {
        assert_eq!(
            tr(
                "My cars: 2 of 3 brought around you; 0 linked to their garage record, the rest are the same models; not made: Banshee."
            ),
            "我的车：已在你周围放出 2/3 辆；0 辆关联了车库记录，其余是同款车型；未生成：Banshee。"
        );
        assert_eq!(
            tr("My cars: 3 of 3 brought around you, each linked to its garage record."),
            "我的车：已在你周围放出 3/3 辆，每辆都关联了车库记录。"
        );
        let why = "Not yet: the executable has not been checked.";
        assert_eq!(
            tr(&format!("May not work here: {why}")),
            format!("这里可能无效：{}", tr(why))
        );
        assert_eq!(
            tr("Gizmo text. May not work in 6M."),
            "Gizmo text.在 6M 中可能无效。"
        );
    }

    #[test]
    fn text_that_does_not_match_is_not_captured() {
        let p = parse("Asked for {hour}:00.");
        assert!(capture(&p, "Asked for 7:30.").is_none());
        assert_eq!(capture(&p, "Asked for 7:00.").unwrap(), ["7"]);
    }

    #[test]
    fn unknown_text_and_names_stay_english() {
        assert_eq!(tr("Pegassi Zentorno"), "Pegassi Zentorno");
        assert_eq!(tr("12 / 40"), "12 / 40");
        assert_eq!(tr_static("Some Model Name"), "Some Model Name");
    }

    #[test]
    fn every_plain_entry_translates_and_reverses() {
        for &(en, _) in zh_cn::ENTRIES {
            if !en.contains(['{', '}']) {
                assert_eq!(tr(en), table().exact[en].as_str(), "{en}");
            }
        }
        let zh = tr_static("Settings");
        assert_ne!(zh, "Settings", "the Settings tab is in the table");
        assert_eq!(original(zh), "Settings");
    }

    #[test]
    fn segment_options_are_translated_once() {
        static OPTS: &[&str] = &["Settings", "Unknown Thing"];
        let a = tr_opts(OPTS);
        assert_eq!(a[0], tr_static("Settings"));
        assert_eq!(a[1], "Unknown Thing");
        assert!(std::ptr::eq(a, tr_opts(OPTS)));
    }

    /// Paints a few pages with the system fonts into the temp folder
    /// (`ghst-zh-*.png`), to look the Chinese over without the game:
    /// `cargo test -p leonida-menu writes_chinese_previews -- --ignored`.
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn writes_chinese_previews() {
        use crate::app::App;
        use crate::model::Input;

        let _one = crate::knobs::TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let mut app = App::new(Box::new(crate::gdi::Gdi));
        let pages: &[(&str, &[Input])] = &[
            ("player", &[Input::Toggle]),
            ("settings", &[Input::TabPrev]),
            (
                "vehicles",
                &[
                    Input::TabNext,
                    Input::TabNext,
                    Input::TabNext,
                    Input::TabNext,
                ],
            ),
        ];
        for (name, inputs) in pages {
            for &input in *inputs {
                app.handle(input);
            }
            let mut last = None;
            for _ in 0..40 {
                std::thread::sleep(std::time::Duration::from_millis(25));
                last = app.repaint(1.0).or(last);
            }
            let l = last.expect("a page was painted");
            let rgb = l.over([12, 16, 20, 255]);
            let path = std::env::temp_dir().join(format!("ghst-zh-{name}.png"));
            crate::paint::write_png(&path, l.width, l.height, &rgb).expect("write preview");
            eprintln!("{}", path.display());
        }
    }
}
