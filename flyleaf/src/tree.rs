//! The document, as a tree.
//!
//! One renderer per TOML type rather than per schema: the tree knows no
//! vocabulary, so there is nothing to special-case and no allowlist to write.
//!
//! Scalars are editable and structure is not: a key can have its value changed,
//! and adding, deleting, or renaming one is deferred.
//!
//! Which keys are shown and not edited is the application's to say, through a
//! [`Policy`], and the tree itself knows no key names. slipcase-desktop's
//! answer is the two keys its format requires and the table holding one; a
//! policy with nothing to say is `()`.
//!
//! Written in slipcase-desktop as its metadata editor and moved here on
//! 2026-09-07, which is why the measurements below name that application and
//! its containers: they were made there, and the code they are about is this.
//
// Author: David M. Anderson
// Built with AI assistance (Claude, Anthropic)

use std::borrow::Cow;

use egui::{self, Ui};

// `tr` rather than the `t` every other file in the fleet imports: this one has
// called a table `t` since it was written, in a dozen bindings and two function
// signatures, and renaming those to win a single letter would churn a widget
// that is held to golden files byte for byte. The lookup is the same function.
use crate::i18n::t as tr;
use flyleaf_core::toml_edit::{
    Array, Datetime, Decor, DocumentMut, InlineTable, Item, Table, Value,
};

use flyleaf_core::{
    add_inline_key, add_key, comment_beside, comments_before, convert, convert_element,
    convert_inline_key, convert_key, push_element, remove_element, remove_inline_key, remove_key,
    rename_inline_key, rename_key, set_comment_beside, set_comments_before, set_trailing_comments,
    set_value, trailing_comments, Kind,
};

/// What the button that removes a key is marked with.
///
/// A wastebasket, because the control is destructive and has to look it. The
/// first version used U+2715, which is in none of egui's default fonts and drew
/// a replacement box: an empty square beside rows that carry real checkboxes
/// for their booleans, which is how somebody comes to press one thinking it
/// toggles something. A test holds the glyph against the fonts.
const REMOVE: &str = "\u{1F5D1}";

/// The width a key is given before its value starts, so values line up down a
/// section without a grid, which cannot hold rows of mixed height in document
/// order.
const KEY_WIDTH: f32 = 190.0;

/// The width a value is edited in.
const VALUE_WIDTH: f32 = 320.0;

/// What the application says about the document the tree is showing.
///
/// The tree draws every key the same way unless told otherwise, and this is
/// how it is told. Both answers default to "nothing special", so a policy
/// that has nothing to say is an empty `impl`.
pub trait Policy {
    /// Whether the key at this path is shown and not edited, renamed, or
    /// removed. A protected table protects everything under it, which is the
    /// implementation's to arrange: the tree asks about each path on its own.
    fn protected(&self, _path: &[String]) -> bool {
        false
    }

    /// Whether a new entry may *not* be added at this path.
    ///
    /// `protected` is about a key that is already in the document: it is shown
    /// and not edited, renamed or removed. This is about one that is not there
    /// yet — the "add a key" row under a table, the *Add* button under an
    /// array, and the comment that can be appended after the last item. A
    /// policy that protects every key still offers all three unless it seals
    /// them too, and an application with no save beneath the tree then shows a
    /// row of editing controls that would change a document nothing writes.
    ///
    /// Slipcase Query is the case that found this: it draws the tree read-only, and
    /// its first store screenshots came back showing *Add* buttons under a
    /// listing that says the application never writes a container.
    ///
    /// The path is the table or array being added to; the document itself is
    /// the empty path, which is what the trailing comment asks about.
    fn sealed(&self, _path: &[String]) -> bool {
        false
    }

    /// How a protected string reads.
    ///
    /// Only a protected string comes through here. An editable one is shown as
    /// it is, because a `TextEdit` writes what it shows back into the document
    /// the moment the field is touched, and a display transformation on a
    /// value somebody can type into is a rewrite of their document.
    fn display_protected<'a>(&self, value: &'a str) -> Cow<'a, str> {
        Cow::Borrowed(value)
    }
}

/// The policy with nothing to say: every key is editable and every string
/// reads as it is.
impl Policy for () {}

/// Every key shown and none of them editable, nothing to be added anywhere:
/// the shape an application with no save beneath the tree wants.
///
/// The tree edits; a `TextEdit` writes what it shows back into the document
/// the moment the field is touched. This policy is how a window that only
/// reads asks the widget for the reading half of itself, and it answers for
/// every path without looking at it, since a tree where one key was editable
/// and the rest were not is harder to reason about than either.
#[derive(Default, Clone, Copy)]
pub struct ReadOnly {
    display: Option<for<'a> fn(&'a str) -> Cow<'a, str>>,
}

impl ReadOnly {
    /// Read-only, with every string shown as it is.
    #[must_use]
    pub const fn new() -> Self {
        Self { display: None }
    }

    /// Read-only, with every string shown through `display` first.
    ///
    /// For an application whose values can carry what a reader should not
    /// take at face value: a name with a bidirectional override in it reads
    /// backwards on the row it is drawn on and costs nothing in width to do
    /// it, and an escaping function here is what shows the override instead.
    /// Every string is protected under this policy, so every string passes
    /// through it.
    #[must_use]
    pub const fn displaying(display: for<'a> fn(&'a str) -> Cow<'a, str>) -> Self {
        Self {
            display: Some(display),
        }
    }
}

impl Policy for ReadOnly {
    fn protected(&self, _path: &[String]) -> bool {
        true
    }

    fn sealed(&self, _path: &[String]) -> bool {
        true
    }

    fn display_protected<'a>(&self, value: &'a str) -> Cow<'a, str> {
        match self.display {
            Some(display) => display(value),
            None => Cow::Borrowed(value),
        }
    }
}

/// How many entries a document may have and still open every section at
/// first sight.
///
/// Measured on 2026-09-07 with the window up: a `Cargo.lock` of 436 packages,
/// about 2,500 entries, costs 25 MB resident over the empty window, and one
/// five times that costs 93 MB, so memory is not what decides this. Reading
/// is: four hundred open sections are a wall, and a document that size is
/// navigated by opening what one came for. Below this every section is open,
/// which is right for a configuration file somebody wants to see whole.
const OPEN_ALL_UP_TO: usize = 200;

/// What every row is drawn with: the application's policy, and how sections
/// open. One argument rather than three, for the same reason as [`Siblings`].
struct Tree<'a> {
    policy: &'a dyn Policy,
    /// Whether a section not yet touched starts open.
    open_by_default: bool,
    /// An [`open_all`] asked for this frame, applied to every section and
    /// then forgotten.
    force_open: Option<bool>,
}

fn open_all_id() -> egui::Id {
    egui::Id::new("flyleaf::open_all")
}

fn selection_id() -> egui::Id {
    egui::Id::new("flyleaf::selection")
}

fn typing_id() -> egui::Id {
    egui::Id::new("flyleaf::typing")
}

/// Every field's text in progress, by the field's id: a key being renamed,
/// a datetime half typed, a name for a key to add. One map rather than an
/// entry per field so that all of it can be forgotten at once.
#[derive(Clone, Default)]
struct Typing(std::collections::HashMap<egui::Id, String>);

fn typed(ui: &Ui, id: egui::Id) -> Option<String> {
    ui.data(|d| d.get_temp::<Typing>(typing_id()))
        .and_then(|t| t.0.get(&id).cloned())
}

fn set_typed(ui: &Ui, id: egui::Id, text: String) {
    ui.data_mut(|d| {
        d.get_temp_mut_or_default::<Typing>(typing_id())
            .0
            .insert(id, text);
    });
}

/// What was typed into a field, taken out once the field has been left and
/// its text committed or dropped, so that nothing lingers to be committed
/// twice.
fn take_typed(ui: &Ui, id: egui::Id) -> Option<String> {
    ui.data_mut(|d| {
        d.get_temp_mut_or_default::<Typing>(typing_id())
            .0
            .remove(&id)
    })
}

/// Forget every field's text in progress, and take the focus from whichever
/// field has it.
///
/// For the caller that has just put the document back to an earlier state:
/// a key field commits what was typed into it when it loses focus, so
/// without this an undo while renaming would be followed by the rename
/// being made again from the field's own copy of the name.
pub fn forget_typing(ctx: &egui::Context) {
    ctx.data_mut(|d| d.remove_temp::<Typing>(typing_id()));
    ctx.memory_mut(|m| {
        if let Some(id) = m.focused() {
            m.surrender_focus(id);
        }
    });
}

/// Open or close every section the next time the tree is drawn.
///
/// A section remembers its own state in egui's memory, so this is a request
/// made once and consumed by the next [`render`], not a setting.
pub fn open_all(ctx: &egui::Context, open: bool) {
    ctx.data_mut(|d| d.insert_temp(open_all_id(), open));
    ctx.request_repaint();
}

/// The number of entries a document holds: every value, and every table,
/// inline table and array-of-tables element that holds them.
fn entries(t: &Table) -> usize {
    t.iter()
        .map(|(_, item)| match item {
            Item::None => 0,
            Item::Value(v) => value_entries(v),
            Item::Table(t) => 1 + entries(t),
            Item::ArrayOfTables(a) => a.iter().map(|t| 1 + entries(t)).sum(),
        })
        .sum()
}

fn value_entries(v: &Value) -> usize {
    match v {
        Value::InlineTable(t) => 1 + t.iter().map(|(_, v)| value_entries(v)).sum::<usize>(),
        _ => 1,
    }
}

/// Render a document, and let its scalars, structure and comments be edited.
///
/// Returns the path of the row that has keyboard focus, which is the row
/// somebody is working in: the key field or the value field of a row, or the
/// name field of a section. `None` when nothing in the tree has focus.
pub fn render(ui: &mut Ui, doc: &mut DocumentMut, policy: &dyn Policy) -> Option<Vec<String>> {
    let tree = Tree {
        policy,
        open_by_default: entries(doc.as_table()) <= OPEN_ALL_UP_TO,
        force_open: ui.data_mut(|d| d.remove_temp::<bool>(open_all_id())),
    };
    // Cleared before the rows are drawn and set by whichever row has focus,
    // so what is returned is this frame's answer and not last frame's.
    ui.data_mut(|d| d.remove_temp::<Vec<String>>(selection_id()));

    let mut path: Vec<String> = Vec::new();
    table(ui, doc.as_table_mut(), &mut path, &tree);

    // Comments after the last item attach to no key, so no row can carry
    // them. Dropping them would tell a reader their file holds less than it
    // does, so they have a place of their own, and a way to be added.
    let trailing = trailing_comments(doc);
    ui.add_space(8.0);
    if !trailing.is_empty() {
        // Set off from the last row, since they belong to nothing above.
        // Only where there are some: a separator is as wide as the window,
        // and `an_integer_stays_beside_its_key` measures the tree's width.
        ui.separator();
    }
    comments_field(ui, &path, "trailing", &trailing, |lines| {
        set_trailing_comments(doc, lines);
    });
    if !tree.policy.sealed(&[]) && ui.small_button(tr("add a comment at the end")).clicked() {
        let mut lines = trailing;
        lines.push(String::new());
        set_trailing_comments(doc, &lines);
        focus(ui, slot_id(&path, "trailing", lines.len() - 1));
    }

    ui.data_mut(|d| d.get_temp::<Vec<String>>(selection_id()))
}

/// Every entry of a table, in the order the document wrote them.
/// What a kind is called in the language the tree is drawn in.
///
/// `flyleaf_core::Kind::label` stays the canonical English and is not touched:
/// it is the model's name for a kind, `tests/golden.rs` builds golden filenames
/// out of it, and a model crate that knew about translation would be the wrong
/// crate knowing it. This is the drawing's copy, and it is a `match` rather
/// than a table so that a kind added to the model fails to compile here until
/// somebody has written its word.
///
/// The words are the editor's own rather than TOML's — TOML says *string* and
/// this says *text* — so they are translated like any other label a person
/// reads. Only the format's own syntax would stay in English, and none of it
/// is drawn.
fn kind_label(kind: Kind) -> &'static str {
    match kind {
        Kind::Text => tr("text"),
        Kind::Integer => tr("integer"),
        Kind::Float => tr("float"),
        Kind::Boolean => tr("boolean"),
        Kind::OffsetDateTime => tr("offset date-time"),
        Kind::LocalDateTime => tr("local date-time"),
        Kind::LocalDate => tr("local date"),
        Kind::LocalTime => tr("local time"),
        Kind::Array => tr("array"),
        Kind::InlineTable => tr("inline table"),
        Kind::Table => tr("table"),
    }
}

fn table(ui: &mut Ui, t: &mut Table, path: &mut Vec<String>, tree: &Tree<'_>) {
    // Taken before the loop borrows the table, so a row can say whether the
    // name being typed into it is one of its own siblings.
    let siblings: Vec<String> = t.iter().map(|(k, _)| k.to_owned()).collect();
    let mut change = None;
    let mut rows = Siblings {
        names: &siblings,
        change: &mut change,
        kinds: &Kind::ALL,
    };

    for (mut key, item) in t.iter_mut() {
        let name = key.get().to_owned();
        path.push(name.clone());
        entry(ui, &name, item, key.leaf_decor_mut(), path, &mut rows, tree);
        path.pop();
    }

    if !tree.policy.sealed(path) {
        add_row(ui, path, &siblings, &Kind::ALL, &mut change);
    }

    if let Some(change) = change {
        apply(t, change);
    }
}

/// One entry: a section for anything holding entries, a row for anything
/// else. `above` is the key's own decor, where a comment above a key lives.
fn entry(
    ui: &mut Ui,
    name: &str,
    item: &mut Item,
    above: &mut Decor,
    path: &mut Vec<String>,
    siblings: &mut Siblings<'_>,
    tree: &Tree<'_>,
) {
    match item {
        // A key that was removed. Nothing was written for it and nothing shows.
        Item::None => {}
        Item::Value(v) => value(ui, name, v, above, path, siblings, tree),
        Item::Table(t) => {
            // A `[header]` carries its own comments rather than the key's,
            // and a comment added to it goes there.
            comments_above(ui, path, "above key", above);
            comments_above(ui, path, "above", t.decor_mut());
            // A table can always be written inline, and that is the only
            // other thing it can be.
            let becomes = |k: Kind| k == Kind::InlineTable;
            let menu = Menu {
                label: tr("table"),
                current: Some(Kind::Table),
                becomes: &becomes,
            };
            section(ui, name, tree, |ui| {
                // Inside the section rather than beside its header: a
                // `CollapsingHeader` draws its body as well as its title, and a
                // body laid out sideways is what putting one in a row gives.
                controls(ui, name, path, siblings, tree, &menu, t.decor_mut());
                table(ui, t, path, tree);
            });
        }
        Item::ArrayOfTables(a) => {
            // Neither a section nor a leaf: a section whose children are
            // numbered sections, one per table. It is neither one table nor a
            // value, and becomes nothing.
            comments_above(ui, path, "above", above);
            let becomes = |_: Kind| false;
            let menu = Menu {
                label: tr("array of tables"),
                current: None,
                becomes: &becomes,
            };
            section(ui, name, tree, |ui| {
                controls(ui, name, path, siblings, tree, &menu, above);
                for (n, t) in a.iter_mut().enumerate() {
                    let label = format!("[{n}]");
                    path.push(label.clone());
                    comments_above(ui, path, "above", t.decor_mut());
                    section(ui, &label, tree, |ui| {
                        table(ui, t, path, tree);
                    });
                    path.pop();
                }
            });
        }
    }
}

/// One value: an inline table or an array is a section, everything else is a
/// row.
fn value(
    ui: &mut Ui,
    name: &str,
    v: &mut Value,
    above: &mut Decor,
    path: &mut Vec<String>,
    siblings: &mut Siblings<'_>,
    tree: &Tree<'_>,
) {
    // A comment above the key is a line of its own, as it is in the file; a
    // comment beside the value sits in the value's suffix and stays beside
    // it. They were one label after the value until 2026-09-07, when the
    // one above the first key of a document vanished: the label sat after a
    // 320-point field and truncated to nothing in a window the source pane
    // had half of. Found by hand; the headless frame is wide enough to hide
    // it.
    comments_above(ui, path, "above", above);

    // What a section could become is decided before its body borrows it.
    // An inline table can be written as a table where the container holds
    // tables; an array can become its one element's kind where it has one.
    let single = match v {
        Value::Array(a) if a.len() == 1 => a.get(0).cloned(),
        _ => None,
    };
    let holds_tables = siblings.kinds.contains(&Kind::Table);
    let kinds = siblings.kinds;

    match v {
        Value::InlineTable(_) | Value::Array(_) => {
            // A comment after a section's closing bracket has no row to sit
            // beside, so it is a line above the section, like the others.
            beside_as_line(ui, path, v);
            let (label, current, becomes): (&str, Option<Kind>, Becomes) =
                if matches!(v, Value::InlineTable(_)) {
                    (
                        tr("inline table"),
                        Some(Kind::InlineTable),
                        Box::new(move |k: Kind| k == Kind::Table && holds_tables),
                    )
                } else {
                    (
                        tr("array"),
                        Some(Kind::Array),
                        Box::new(move |k: Kind| {
                            single
                                .as_ref()
                                .is_some_and(|e| kinds.contains(&k) && convert(e, k).is_some())
                        }),
                    )
                };
            let menu = Menu {
                label,
                current,
                becomes: &*becomes,
            };
            section(ui, name, tree, |ui| {
                controls(ui, name, path, siblings, tree, &menu, above);
                match v {
                    Value::InlineTable(t) => inline_table(ui, t, path, tree),
                    Value::Array(a) => array(ui, a, path, tree),
                    _ => {}
                }
            });
        }
        _ => row(ui, name, v, above, path, siblings, tree),
    }
}

/// An array's elements, one row or section each, and the way to add one.
///
/// An element is named by its index, which is not a key and cannot be
/// renamed; what can be done to it is what can be done to any value.
fn array(ui: &mut Ui, a: &mut Array, path: &mut Vec<String>, tree: &Tree<'_>) {
    let mut change = None;

    for (i, v) in a.iter_mut().enumerate() {
        let label = format!("[{i}]");
        path.push(label.clone());
        element(ui, i, &label, v, path, tree, &mut change);
        path.pop();
    }

    if !tree.policy.sealed(path) {
        let id = ui.make_persistent_id((path.join("."), "add"));
        let mut kind: Kind = ui
            .data_mut(|d| d.get_temp(id.with("kind")))
            .unwrap_or(Kind::Text);
        ui.horizontal(|ui| {
            ui.add_space(KEY_WIDTH);
            egui::ComboBox::from_id_salt(id.with("kind picker"))
                .selected_text(kind_label(kind))
                .show_ui(ui, |ui| {
                    for one in Kind::VALUES {
                        if ui
                            .selectable_value(&mut kind, one, kind_label(one))
                            .clicked()
                        {
                            ui.data_mut(|d| d.insert_temp(id.with("kind"), one));
                        }
                    }
                });
            if ui.button(tr("Add")).clicked() {
                change = Some(ArrayChange::Push(kind));
            }
        });
    }

    if let Some(change) = change {
        apply_array(a, change);
    }
}

/// One element of an array.
fn element(
    ui: &mut Ui,
    index: usize,
    label: &str,
    v: &mut Value,
    path: &mut Vec<String>,
    tree: &Tree<'_>,
    change: &mut Option<ArrayChange>,
) {
    // In a multi-line array a comment sits before its element, in the
    // element's own prefix, and is a line of its own here; on one line it
    // sits after, and stays beside.
    comments_above(ui, path, "above", v.decor_mut());

    let single = match v {
        Value::Array(a) if a.len() == 1 => a.get(0).cloned(),
        _ => None,
    };
    let name = |ui: &mut Ui| {
        ui.label(egui::RichText::new(label).weak());
        false
    };
    // Through `delete_button` for the reason a key's bin goes through it: a
    // protected line offers no way to remove what it is showing. An array
    // element drawn with its own bin is a hole in exactly the tree that has
    // nothing else to click — the read-only one, where every key is a label
    // and the bin is the only live control left on the row.
    let protected = tree.policy.protected(path);
    let mut removed = false;
    let remove = |ui: &mut Ui| {
        removed = delete_button(ui, protected, tr("Remove this element"));
    };

    let asked = match v {
        Value::InlineTable(_) | Value::Array(_) => {
            beside_as_line(ui, path, v);
            let (label, current, becomes): (&str, Option<Kind>, Becomes) =
                if matches!(v, Value::InlineTable(_)) {
                    (
                        tr("inline table"),
                        Some(Kind::InlineTable),
                        Box::new(|_| false),
                    )
                } else {
                    (
                        tr("array"),
                        Some(Kind::Array),
                        Box::new(move |k: Kind| {
                            single.as_ref().is_some_and(|e| convert(e, k).is_some())
                        }),
                    )
                };
            let menu = Menu {
                label,
                current,
                becomes: &*becomes,
            };
            let slots = Slots {
                above: true,
                beside: false,
            };
            section(ui, label, tree, |ui| {
                let asked = line_of(
                    ui,
                    path,
                    true,
                    name,
                    |ui| Reported::asked(row_menu(ui, &menu, &Kind::VALUES, slots)),
                    remove,
                );
                match v {
                    Value::InlineTable(t) => inline_table(ui, t, path, tree),
                    Value::Array(a) => array(ui, a, path, tree),
                    _ => {}
                }
                asked
            })
            .flatten()
        }
        _ => line_of(
            ui,
            path,
            true,
            name,
            |ui| scalar(ui, v, path, tree, &Kind::VALUES, true),
            remove,
        ),
    };
    if removed {
        *change = Some(ArrayChange::Remove(index));
        return;
    }
    match asked {
        Some(Asked::Become(kind)) => *change = Some(ArrayChange::Convert(index, kind)),
        Some(Asked::CommentAbove) => add_comment_above(ui, path, v.decor_mut()),
        Some(Asked::CommentBeside) => add_comment_beside(ui, path, v),
        None => {}
    }
}

/// A change to an array's elements, gathered while they are drawn and made
/// once the loop over them has let go of the array.
#[derive(Clone, Copy)]
enum ArrayChange {
    Remove(usize),
    Push(Kind),
    Convert(usize, Kind),
}

fn apply_array(a: &mut Array, change: ArrayChange) {
    match change {
        ArrayChange::Remove(i) => {
            remove_element(a, i);
        }
        ArrayChange::Push(kind) => {
            push_element(a, kind);
        }
        ArrayChange::Convert(i, kind) => {
            convert_element(a, i, kind);
        }
    }
}

/// An inline table's entries. TOML 1.1 lets one span lines, so its keys can
/// carry comments of their own.
///
/// Its keys can be added to, renamed, and removed like any other table's. They
/// could not at first, and the buttons were drawn anyway and did nothing, which
/// is how somebody comes to press one twice and wonder what is broken. Being
/// written on one line is a fact about how it is laid out and not about what
/// can be done to it.
fn inline_table(ui: &mut Ui, t: &mut InlineTable, path: &mut Vec<String>, tree: &Tree<'_>) {
    let siblings: Vec<String> = t.iter().map(|(k, _)| k.to_owned()).collect();
    let mut change = None;
    let mut rows = Siblings {
        names: &siblings,
        change: &mut change,
        kinds: &Kind::VALUES,
    };

    for (mut key, v) in t.iter_mut() {
        let name = key.get().to_owned();
        path.push(name.clone());
        value(ui, &name, v, key.leaf_decor_mut(), path, &mut rows, tree);
        path.pop();
    }

    // Values only: an inline table holds no tables.
    if !tree.policy.sealed(path) {
        add_row(ui, path, &siblings, &Kind::VALUES, &mut change);
    }

    if let Some(change) = change {
        apply_inline(t, change);
    }
}

/// What a string value reads as in the tree.
///
/// A protected string is a display rather than a field — the policy disables
/// the widget — and it is the policy's to say how it reads. slipcase-desktop's
/// escapes it, because one of its two protected strings is a file name and its
/// format requires a name be shown with bidirectional formatting characters
/// escaped: a payload called `report<U+202E>fdp.exe` once read
/// `reportfdp.exe` in this tree, two rows under a card that escaped it,
/// because egui gives such a character zero advance width. Found by hand on
/// Windows on 2026-08-29; the measurement lives with that policy.
///
/// **An editable string is deliberately left alone**, which is why this takes
/// the flag rather than passing everything through the policy. A display
/// transformation on a value somebody can type into is lossy: the eight
/// characters `\u{202E}` would be written back as themselves the first time
/// the field was touched, so a document merely mentioning such a character
/// would gain them. `src/main.rs` records the same reasoning where the
/// Extract-to dialog prefills a filename.
fn displayed<'a>(value: &'a str, editable: bool, policy: &dyn Policy) -> Cow<'a, str> {
    if editable {
        Cow::Borrowed(value)
    } else {
        policy.display_protected(value)
    }
}

/// What a row knows about the table it is drawn in: the names already taken,
/// so it can refuse one, and the one change the table will make once its rows
/// have been drawn, so it can ask for it.
///
/// The two always travel together, and they are one argument rather than two
/// because a row is drawn through several functions that each carry the path,
/// the policy, and the widget besides.
struct Siblings<'a> {
    names: &'a [String],
    change: &'a mut Option<Change>,
    /// The kinds the container can hold: everything for a table, values for
    /// an inline table, which is what a row offers when asked what its value
    /// could become.
    kinds: &'static [Kind],
}

/// A change to a table's own entries, gathered while its rows are drawn and
/// made once the loop over them has let go of it.
enum Change {
    Delete(String),
    Rename(String, String),
    Add(String, Kind),
    Convert(String, Kind),
}

/// Make the change the rows asked for.
fn apply(t: &mut Table, change: Change) {
    match change {
        Change::Delete(name) => {
            remove_key(t, &name);
        }
        Change::Rename(from, to) => {
            rename_key(t, &from, &to);
        }
        Change::Add(name, kind) => {
            add_key(t, &name, kind);
        }
        Change::Convert(name, kind) => {
            convert_key(t, &name, kind);
        }
    }
}

/// The same, for a table written on one line.
fn apply_inline(t: &mut InlineTable, change: Change) {
    match change {
        Change::Delete(name) => {
            remove_inline_key(t, &name);
        }
        Change::Rename(from, to) => {
            rename_inline_key(t, &from, &to);
        }
        Change::Add(name, kind) => {
            add_inline_key(t, &name, kind);
        }
        Change::Convert(name, kind) => {
            convert_inline_key(t, &name, kind);
        }
    }
}

/// What a row's menu was asked for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Asked {
    /// Become another kind.
    Become(Kind),
    /// Gain a comment line above.
    CommentAbove,
    /// Gain a comment beside the value.
    CommentBeside,
}

/// What a row's value widget reports back: whether it has focus, and what
/// its menu was asked for.
struct Reported {
    focused: bool,
    asked: Option<Asked>,
}

impl Reported {
    fn asked(asked: Option<Asked>) -> Self {
        Self {
            focused: false,
            asked,
        }
    }
}

/// Whether a thing could become a kind.
type Becomes = Box<dyn Fn(Kind) -> bool>;

/// What a row's menu says about the thing it is on: the word for what it
/// is, its kind where it has one, and which other kinds it could become.
struct Menu<'a> {
    label: &'static str,
    current: Option<Kind>,
    becomes: &'a dyn Fn(Kind) -> bool,
}

/// Which comment slots a row's menu can offer to fill.
#[derive(Clone, Copy)]
struct Slots {
    above: bool,
    beside: bool,
}

/// What a value is, as a small button, and what can be done to it, as the
/// button's menu: every other kind the container holds, enabled where the
/// value reads as it, and a comment to add where there is room for one. A
/// kind that would be a guess is shown and cannot be chosen, which is how
/// somebody learns that `true` does not become `1` without being told.
fn row_menu(ui: &mut Ui, menu: &Menu<'_>, options: &[Kind], slots: Slots) -> Option<Asked> {
    let mut chosen = None;
    ui.menu_button(egui::RichText::new(menu.label).weak().small(), |ui| {
        for kind in options.iter().copied().filter(|k| Some(*k) != menu.current) {
            if ui
                .add_enabled((menu.becomes)(kind), egui::Button::new(kind_label(kind)))
                .clicked()
            {
                chosen = Some(Asked::Become(kind));
                ui.close();
            }
        }
        if slots.above || slots.beside {
            ui.separator();
        }
        if slots.above && ui.button(tr("Add comment above")).clicked() {
            chosen = Some(Asked::CommentAbove);
            ui.close();
        }
        if slots.beside && ui.button(tr("Add comment beside")).clicked() {
            chosen = Some(Asked::CommentBeside);
            ui.close();
        }
    });
    chosen
}

/// The widget a value gets, chosen by its TOML type and nothing else, then
/// its menu, then the comment beside it where there is one.
///
/// Reads the current value to seed the widget and returns a replacement rather
/// than writing through the borrow it is holding. [`set_value`] puts back the
/// decor the old value carried. Says whether the widget has focus, which is
/// what makes its row the selected one.
fn scalar(
    ui: &mut Ui,
    v: &mut Value,
    path: &[String],
    tree: &Tree<'_>,
    kinds: &[Kind],
    removable: bool,
) -> Reported {
    let editable = !tree.policy.protected(path);
    let id = ui.make_persistent_id(path.join("."));
    let mut focused = false;

    let replacement = match &*v {
        Value::String(s) => {
            let mut text = displayed(s.value(), editable, tree.policy).into_owned();
            let field = egui::TextEdit::singleline(&mut text).desired_width(VALUE_WIDTH);
            let response = ui.add_enabled(editable, field);
            focused = response.has_focus();
            response.changed().then(|| Value::from(text))
        }
        Value::Integer(i) => {
            // Where every other value starts. Right-aligned was the first
            // answer; a column of one number, right-aligned while
            // the float beside it in the same widget is not, reads as a mistake
            // rather than as alignment.
            let mut n = *i.value();
            let response = ui.add_enabled(editable, egui::DragValue::new(&mut n));
            focused = response.has_focus();
            response.changed().then(|| Value::from(n))
        }
        // Text rather than a `DragValue`, which clamps `nan` to `inf` and
        // rounds what it shows; the writer's spelling stays until it is edited.
        Value::Float(f) => {
            let current = f.display_repr();
            let field = buffered_text(ui, id, &current, editable);
            focused = field.focused;
            match parse_float(field.text.trim()) {
                Some(parsed) if field.changed => Some(parsed),
                Some(_) => None,
                None => {
                    ui.label(
                        egui::RichText::new(tr("not a number; not saved"))
                            .color(ui.visuals().error_fg_color),
                    );
                    None
                }
            }
        }
        Value::Boolean(b) => {
            let mut shown = *b.value();
            let response = ui.add_enabled(editable, egui::Checkbox::new(&mut shown, ""));
            focused = response.has_focus();
            response.changed().then(|| Value::from(shown))
        }
        // All four shapes format themselves, and which one it is is written in
        // the value rather than in a wrapper this would have to unpack. A
        // half-typed one is not a datetime, so this is the one field whose
        // in-progress text has to outlive the frame it was typed in.
        Value::Datetime(d) => {
            let current = d.value().to_string();
            let field = buffered_text(ui, id, &current, editable);
            focused = field.focused;
            // What the field is showing, rather than what was typed into it
            // this frame. A keystroke happens on one frame and the text stays
            // on screen for every frame after, so reading the keystroke made
            // the refusal below appear for a sixtieth of a second and vanish
            // while the text it was about was still sitting there.
            //
            // Trimmed, because a space either side is a typing artefact rather
            // than something somebody meant.
            match parse_datetime(field.text.trim()) {
                Some(parsed) if field.changed => Some(Value::from(parsed)),
                Some(_) => None,
                // Said in the colour this theme uses for things that are wrong.
                // A weak grey note beside a field is one nobody sees, and what
                // it is not saying is that the value is being refused: TOML
                // wants two digits in an hour, so `9:00:00` is not a time and
                // `09:00:00` is, which is not a difference anybody guesses at.
                None => {
                    ui.label(
                        egui::RichText::new(tr("not a date or time; not saved"))
                            .color(ui.visuals().error_fg_color),
                    );
                    None
                }
            }
        }
        // Sections, drawn by `value` and never handed here.
        Value::Array(_) | Value::InlineTable(_) => None,
    };

    if let Some(new) = replacement {
        set_value(v, new);
    }

    let beside = comment_beside(v.decor());
    let asked = if editable {
        let becomes = |k: Kind| convert(v, k).is_some();
        let menu = Menu {
            label: kind_label(Kind::of_value(v)),
            current: Some(Kind::of_value(v)),
            becomes: &becomes,
        };
        let slots = Slots {
            above: true,
            beside: beside.is_none(),
        };
        row_menu(ui, &menu, kinds, slots)
    } else {
        None
    };

    // The comment is capped so it cannot eat the room the remove control
    // needs, and truncates instead.
    //
    // Uncapped, a comment long enough to fill the row pushed that control
    // clean out of the window, and the only way to reach it was to widen
    // the window. Found on Apple silicon by zooming, which shrinks the
    // space a row has in points; then reproduced at 1x on an ordinary
    // display with a one-line comment, which is what showed it was nothing
    // to do with zoom or with the machine.
    //
    // Anchoring the control to the right edge instead — a right-to-left
    // layout — fixes the clipping and was tried first. It spreads every row
    // to the full window width, which `an_integer_stays_beside_its_key`
    // forbids for its own reason, and that test caught it.
    if let Some(current) = beside {
        let room = (ui.available_width() - remove_room(ui, removable)).max(0.0);
        let committed = comment_field(ui, slot_id(path, "beside", 0), &current, room);
        focused |= ui.memory(|m| m.has_focus(slot_id(path, "beside", 0)));
        if let Some(text) = committed {
            let text = text.trim();
            set_comment_beside(v.decor_mut(), (!text.is_empty()).then_some(text));
        }
    }
    Reported { focused, asked }
}

/// Read a date or time, putting back the leading zero TOML wants on an hour.
///
/// `19:00` is a time and `9:00` is not, which is the format's grammar rather
/// than anything a person should carry in their head while typing into a field.
/// A single digit before the first colon has one reading and no other, so it
/// gets its zero and is read again. Nothing else is repaired: `18.00.00` and
/// `1800` stay refused, because guessing at those would be guessing.
fn parse_datetime(text: &str) -> Option<Datetime> {
    if let Ok(parsed) = text.parse::<Datetime>() {
        return Some(parsed);
    }

    // The hour is what runs up to the first colon, after a date and its `T`
    // where there is one.
    let (before, rest) = text.split_once(':')?;
    let hour_at = before
        .rfind(|c: char| !c.is_ascii_digit())
        .map_or(0, |i| i + 1);
    let (head, hour) = before.split_at(hour_at);
    if hour.len() != 1 {
        return None;
    }

    format!("{head}0{hour}:{rest}").parse::<Datetime>().ok()
}

/// Read a float as TOML spells one, keeping that spelling. A whole number has
/// one reading in a float's field, so `2` is taken as `2.0`.
fn parse_float(text: &str) -> Option<Value> {
    match text.parse::<Value>().ok()? {
        float @ Value::Float(_) => Some(float),
        whole @ Value::Integer(_) => convert(&whole, Kind::Float),
        _ => None,
    }
}

/// A text field whose in-progress contents survive between frames.
///
/// Re-seeded from the document whenever the field does not have focus, so a
/// buffer left over from another container cannot show a value that is not
/// there. While it does have focus, what was typed is what stays.
/// What a text field is showing, and whether this frame changed it.
struct Field {
    /// What is on screen now, typed or seeded from the document.
    text: String,
    /// Whether a keystroke landed this frame.
    changed: bool,
    /// Whether the field has focus.
    focused: bool,
}

fn buffered_text(ui: &mut Ui, id: egui::Id, current: &str, editable: bool) -> Field {
    let focused = ui.memory(|m| m.has_focus(id));
    let mut text = if focused {
        typed(ui, id).unwrap_or_else(|| current.to_owned())
    } else {
        current.to_owned()
    };

    let field = egui::TextEdit::singleline(&mut text)
        .id(id)
        .desired_width(VALUE_WIDTH);
    let response = ui.add_enabled(editable, field);
    let changed = response.changed();
    if changed {
        set_typed(ui, id, text.clone());
    }

    Field {
        text,
        changed,
        focused: response.has_focus(),
    }
}

/// A collapsing section, open until a person closes it, or closed until they
/// open it where the document is large.
fn section<R>(
    ui: &mut Ui,
    name: &str,
    tree: &Tree<'_>,
    body: impl FnOnce(&mut Ui) -> R,
) -> Option<R> {
    egui::CollapsingHeader::new(name)
        .default_open(tree.open_by_default)
        .open(tree.force_open)
        .show(ui, body)
        .body_returned
}

/// One row of a table or inline table: the key, the value, whatever the
/// document said beside it, and the way to remove it.
fn row(
    ui: &mut Ui,
    name: &str,
    v: &mut Value,
    above: &mut Decor,
    path: &[String],
    siblings: &mut Siblings<'_>,
    tree: &Tree<'_>,
) {
    let protected = tree.policy.protected(path);
    let kinds = siblings.kinds;
    let mut deleted = false;
    let asked = line_of(
        ui,
        path,
        !protected,
        |ui| key_name(ui, name, path, siblings, tree),
        |ui| scalar(ui, v, path, tree, kinds, !protected),
        |ui| deleted = delete_button(ui, protected, tr("Remove this key")),
    );
    if deleted {
        *siblings.change = Some(Change::Delete(name.to_owned()));
        return;
    }
    match asked {
        Some(Asked::Become(kind)) => {
            *siblings.change = Some(Change::Convert(name.to_owned(), kind));
        }
        Some(Asked::CommentAbove) => add_comment_above(ui, path, above),
        Some(Asked::CommentBeside) => add_comment_beside(ui, path, v),
        None => {}
    }
}

/// One line of the tree, whatever it names: the part that names it, the part
/// that holds its value, and the way to remove it. Highlighted and selected
/// when either part has focus. Returns what the value part's menu was asked
/// for, if anything.
fn line_of(
    ui: &mut Ui,
    path: &[String],
    removable: bool,
    name: impl FnOnce(&mut Ui) -> bool,
    value: impl FnOnce(&mut Ui) -> Reported,
    remove: impl FnOnce(&mut Ui),
) -> Option<Asked> {
    // A place for the highlight, taken before the row is drawn so that it is
    // painted under the row rather than over it.
    let background = ui.painter().add(egui::Shape::Noop);
    let mut focused = false;
    let mut asked = None;
    let drawn = ui.horizontal(|ui| {
        ui.scope(|ui| {
            ui.set_min_width(KEY_WIDTH);
            focused |= name(ui);
        });
        let reported = value(ui);
        focused |= reported.focused;
        asked = reported.asked;
        if removable {
            remove(ui);
        }
    });
    if focused {
        select(ui, path, background, drawn.response.rect);
    }
    asked
}

/// Mark a row as the one being worked in: a highlight under it, and its path
/// where [`render`] will return it.
fn select(ui: &Ui, path: &[String], background: egui::layers::ShapeIdx, rect: egui::Rect) {
    ui.painter().set(
        background,
        egui::Shape::rect_filled(
            rect,
            3.0,
            ui.visuals().selection.bg_fill.gamma_multiply(0.25),
        ),
    );
    ui.data_mut(|d| d.insert_temp(selection_id(), path.to_vec()));
}

/// The width to keep clear for the control that removes a key, so a comment
/// cannot take it.
///
/// Asked of the style rather than written as a number, because the button is a
/// `small_button` and its size follows the spacing the theme sets: a constant
/// here would be right at one text size and wrong at every other, which is the
/// case the defect showed up in. Protected keys have no such control and get
/// the whole row.
fn remove_room(ui: &Ui, removable: bool) -> f32 {
    if !removable {
        return 0.0;
    }
    let spacing = ui.spacing();
    spacing.interact_size.y + spacing.button_padding.x * 2.0 + spacing.item_spacing.x
}

/// A section's own name, what it is and could become, and the way to remove
/// it, drawn inside the section. `above` is where a comment added to it
/// goes: a table's own decor for a `[header]`, the key's for anything else.
fn controls(
    ui: &mut Ui,
    name: &str,
    path: &[String],
    siblings: &mut Siblings<'_>,
    tree: &Tree<'_>,
    menu: &Menu<'_>,
    above: &mut Decor,
) {
    if tree.policy.protected(path) {
        return;
    }
    let kinds = siblings.kinds;
    let slots = Slots {
        above: true,
        beside: false,
    };
    let mut deleted = false;
    let asked = line_of(
        ui,
        path,
        true,
        |ui| key_name(ui, name, path, siblings, tree),
        |ui| Reported::asked(row_menu(ui, menu, kinds, slots)),
        |ui| deleted = delete_button(ui, false, tr("Remove this key")),
    );
    if deleted {
        *siblings.change = Some(Change::Delete(name.to_owned()));
        return;
    }
    match asked {
        Some(Asked::Become(kind)) => {
            *siblings.change = Some(Change::Convert(name.to_owned(), kind));
        }
        Some(Asked::CommentAbove) => add_comment_above(ui, path, above),
        Some(Asked::CommentBeside) | None => {}
    }
}

/// The key, as a name to read or a name to change. Says whether the field
/// has focus, which is what makes its row the selected one.
fn key_name(
    ui: &mut Ui,
    name: &str,
    path: &[String],
    siblings: &mut Siblings<'_>,
    tree: &Tree<'_>,
) -> bool {
    if tree.policy.protected(path) {
        ui.label(egui::RichText::new(name).strong());
        return false;
    }

    let id = ui.make_persistent_id((path.join("."), "key"));
    let committed = key_field(ui, id, name);

    // Said while it is being typed rather than after, because a name already
    // taken is refused and the field would otherwise just spring back.
    let typed = typed(ui, id);
    let focused = ui.memory(|m| m.has_focus(id));
    if focused {
        if let Some(t) = &typed {
            if t.is_empty() || (t != name && siblings.names.iter().any(|s| s == t)) {
                ui.label(egui::RichText::new(tr("name taken")).italics().weak());
            }
        }
    }

    if let Some(to) = committed {
        if !to.is_empty() && to != name && !siblings.names.contains(&to) {
            *siblings.change = Some(Change::Rename(name.to_owned(), to));
        }
    }
    focused
}

/// A field holding a key's name, which takes effect when it is left.
///
/// Not as it is typed: renaming `first` to `primary` one keystroke at a time
/// would rename it to `f` on the way, and then to `fi`, each one a key of its
/// own.
///
/// What is committed is what was typed, not what the field shows: focus can
/// be gone before the field draws, since egui takes it away on Escape at
/// the start of the frame and a widget drawn earlier can claim it on a
/// click, and the field then shows the document's text again. Measured on
/// 2026-09-07, when a comment edited and left with Escape never reached the
/// document; a key's name had the same defect and nobody had left one that
/// way.
fn key_field(ui: &mut Ui, id: egui::Id, current: &str) -> Option<String> {
    let focused = ui.memory(|m| m.has_focus(id));
    let mut text = if focused {
        typed(ui, id).unwrap_or_else(|| current.to_owned())
    } else {
        current.to_owned()
    };

    let field = egui::TextEdit::singleline(&mut text)
        .id(id)
        .desired_width(KEY_WIDTH - 28.0);
    let response = ui.add(field);
    if response.changed() {
        set_typed(ui, id, text.clone());
    }
    committed_on_leaving(ui, id, &response, current)
}

/// What a field that has just been left should commit: what was typed into
/// it, where that differs from what the document holds.
fn committed_on_leaving(
    ui: &Ui,
    id: egui::Id,
    response: &egui::Response,
    current: &str,
) -> Option<String> {
    if !response.lost_focus() {
        return None;
    }
    take_typed(ui, id).filter(|typed| typed != current)
}

/// The way to remove a line, where removing it is allowed; says whether it
/// was pressed. `hover` names what the line is, because a key and an array
/// element read differently to the person hovering and each has its own
/// catalogue entry.
fn delete_button(ui: &mut Ui, protected: bool, hover: &str) -> bool {
    if protected {
        return false;
    }
    // One press, and nothing reaches the file until Save. Writing is
    // explicit, and this keeps the removing that way too.
    ui.small_button(REMOVE).on_hover_text(hover).clicked()
}

/// The row that adds a key: a name, what it starts as, and Add.
fn add_row(
    ui: &mut Ui,
    path: &[String],
    siblings: &[String],
    kinds: &[Kind],
    change: &mut Option<Change>,
) {
    let id = ui.make_persistent_id((path.join("."), "add"));
    let mut name: String = typed(ui, id).unwrap_or_default();
    let mut kind: Kind = ui
        .data_mut(|d| d.get_temp(id.with("kind")))
        .filter(|k| kinds.contains(k))
        .unwrap_or(Kind::Text);

    ui.horizontal(|ui| {
        ui.scope(|ui| {
            ui.set_min_width(KEY_WIDTH);
            let field = egui::TextEdit::singleline(&mut name)
                .id(id.with("name"))
                .hint_text(tr("add a key"))
                .desired_width(KEY_WIDTH - 28.0);
            if ui.add(field).changed() {
                set_typed(ui, id, name.clone());
            }
        });

        egui::ComboBox::from_id_salt(id.with("kind picker"))
            .selected_text(kind_label(kind))
            .show_ui(ui, |ui| {
                for one in kinds.iter().copied() {
                    if ui
                        .selectable_value(&mut kind, one, kind_label(one))
                        .clicked()
                    {
                        ui.data_mut(|d| d.insert_temp(id.with("kind"), one));
                    }
                }
            });

        let taken = siblings.contains(&name);
        if ui
            .add_enabled(!name.is_empty() && !taken, egui::Button::new(tr("Add")))
            .clicked()
        {
            *change = Some(Change::Add(name.clone(), kind));
            set_typed(ui, id, String::new());
        }
        if taken {
            ui.label(egui::RichText::new(tr("name taken")).italics().weak());
        }
    });
}

/// The id of a comment field: the row's path, which slot, and which line.
/// Made from the path rather than the `Ui` it is drawn in, so that the caller
/// adding a line can ask for its focus before it exists.
fn slot_id(path: &[String], slot: &str, index: usize) -> egui::Id {
    egui::Id::new((path.join("."), "comment", slot.to_owned(), index))
}

/// Ask for the focus a field will have once it is drawn.
fn focus(ui: &Ui, id: egui::Id) {
    ui.memory_mut(|m| m.request_focus(id));
}

/// The comment lines above a row or a section, one field each, as they are
/// in the file. A line committed empty is removed.
fn comments_above(ui: &mut Ui, path: &[String], slot: &str, decor: &mut Decor) {
    let lines = comments_before(decor);
    comments_field(ui, path, slot, &lines, |lines| {
        set_comments_before(decor, lines);
    });
}

/// Comment lines as fields, one each, wherever they live: the writer is
/// called with the lines as they should now be, once any of them has been
/// left with a change.
fn comments_field(
    ui: &mut Ui,
    path: &[String],
    slot: &str,
    lines: &[String],
    write: impl FnOnce(&[String]),
) {
    let mut edited = None;
    for (i, line) in lines.iter().enumerate() {
        let room = ui.available_width();
        if let Some(committed) = comment_field(ui, slot_id(path, slot, i), line, room) {
            let mut lines = lines.to_vec();
            let committed = committed.trim();
            if committed.is_empty() {
                lines.remove(i);
            } else {
                committed.clone_into(&mut lines[i]);
            }
            edited = Some(lines);
        }
    }
    if let Some(lines) = edited {
        write(&lines);
    }
}

/// A comment beside a section, which has no row to sit beside, drawn as a
/// line above it instead.
fn beside_as_line(ui: &mut Ui, path: &[String], v: &mut Value) {
    if let Some(current) = comment_beside(v.decor()) {
        let room = ui.available_width();
        if let Some(text) = comment_field(ui, slot_id(path, "beside", 0), &current, room) {
            let text = text.trim();
            set_comment_beside(v.decor_mut(), (!text.is_empty()).then_some(text));
        }
    }
}

/// One comment as a field: the `#` as a label, the text after it in a field
/// with no frame, which takes effect when it is left, like a key's name.
/// Returns the text committed, where one was.
fn comment_field(ui: &mut Ui, id: egui::Id, current: &str, room: f32) -> Option<String> {
    let focused = ui.memory(|m| m.has_focus(id));
    let mut text = if focused {
        typed(ui, id).unwrap_or_else(|| current.to_owned())
    } else {
        current.to_owned()
    };
    let mut committed = None;
    ui.horizontal(|ui| {
        ui.set_max_width(room);
        ui.label(egui::RichText::new("#").italics().weak());
        let weak = ui.visuals().weak_text_color();
        let field = egui::TextEdit::singleline(&mut text)
            .id(id)
            .frame(egui::Frame::NONE)
            .font(egui::TextStyle::Body)
            .text_color(weak)
            .desired_width(f32::INFINITY);
        let response = ui.add(field);
        if response.changed() {
            set_typed(ui, id, text.clone());
        }
        committed = committed_on_leaving(ui, id, &response, current);
    });
    committed
}

/// Add an empty comment line above, and put the cursor in it.
fn add_comment_above(ui: &Ui, path: &[String], decor: &mut Decor) {
    let mut lines = comments_before(decor);
    lines.push(String::new());
    set_comments_before(decor, &lines);
    focus(ui, slot_id(path, "above", lines.len() - 1));
}

/// Add an empty comment beside a value, and put the cursor in it.
fn add_comment_beside(ui: &Ui, path: &[String], v: &mut Value) {
    set_comment_beside(v.decor_mut(), Some(""));
    focus(ui, slot_id(path, "beside", 0));
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use super::{displayed, render, tr, Policy, ReadOnly};
    use flyleaf_core::toml_edit::DocumentMut;
    use flyleaf_core::Kind;
    use flyleaf_core::{comment_beside, comments_before, trailing_comments};

    /// Would catch a path the read-only policy forgot to protect, which is
    /// the one way a window with no save in it could offer somebody an edit,
    /// and the other half: a table that still accepted a new key.
    #[test]
    fn read_only_protects_and_seals_every_path() {
        for path in [
            vec![],
            vec!["title".to_owned()],
            vec!["governance".to_owned(), "owner".to_owned()],
        ] {
            assert!(ReadOnly::new().protected(&path), "{path:?}");
            assert!(ReadOnly::new().sealed(&path), "{path:?}");
        }
    }

    /// Plain read-only shows a string as it is; one given a display function
    /// shows every string through it.
    #[test]
    fn read_only_shows_through_the_display_function_it_was_given() {
        fn shout(s: &str) -> Cow<'_, str> {
            Cow::Owned(s.to_uppercase())
        }
        assert_eq!(ReadOnly::new().display_protected("as is"), "as is");
        assert_eq!(
            ReadOnly::displaying(shout).display_protected("as is"),
            "AS IS"
        );
    }

    /// A policy that would rewrite every string it was shown, so that a
    /// string reaching it is the finding.
    struct Rewriting;

    impl Policy for Rewriting {
        fn display_protected<'a>(&self, _value: &'a str) -> Cow<'a, str> {
            Cow::Owned("rewritten".to_owned())
        }
    }

    /// A protected string is shown the way the policy says.
    ///
    /// The tree once did this itself, with an escape of its own; what it
    /// checks now is that the policy's answer is what reaches the screen.
    /// slipcase-desktop's escape, and the bidirectional override it exists
    /// for, are tested there, on its policy.
    #[test]
    fn a_protected_string_is_shown_the_way_the_policy_says() {
        assert_eq!(displayed("anything", false, &Rewriting), "rewritten");
    }

    /// A display transformation on a field somebody can type into writes the
    /// transformation back.
    ///
    /// A `TextEdit` bound to what it shows returns it as itself the moment the
    /// field is touched, so a document whose value merely mentioned something
    /// the policy rewrites would gain the rewrite. So an editable string never
    /// reaches the policy, and a policy that rewrites everything is how that
    /// is checked.
    #[test]
    fn an_editable_string_is_shown_as_it_is() {
        assert_eq!(
            displayed("report\u{202E}fdp.exe", true, &Rewriting),
            "report\u{202E}fdp.exe"
        );
    }

    /// Every word the tree actually put on the screen.
    ///
    /// `__run_test_ui` throws the output away, so this does what it does and
    /// keeps it. The fonts are empty for the same reason it empties them —
    /// nothing has to rasterize — and a galley carries its text either way,
    /// which is what makes this readable.
    fn rendered_text(doc: &mut DocumentMut, policy: &dyn Policy) -> Vec<String> {
        fn collect(shape: &egui::Shape, out: &mut Vec<String>) {
            match shape {
                egui::Shape::Text(t) => out.push(t.galley.text().to_owned()),
                egui::Shape::Vec(v) => {
                    for s in v {
                        collect(s, out);
                    }
                }
                _ => {}
            }
        }
        let ctx = egui::Context::default();
        ctx.set_fonts(egui::FontDefinitions::empty());
        let output = ctx.run_ui(egui::RawInput::default(), |ui| {
            render(ui, doc, policy);
        });
        let mut out = Vec::new();
        for clipped in &output.shapes {
            collect(&clipped.shape, &mut out);
        }
        output.drop_without_applying_deltas();
        out
    }

    /// Every control on the tree that writes to the document: the "add a key"
    /// row under each table, the *Add* button under each array, the comment
    /// appended after the last item, and the bin on a line.
    ///
    /// A tree that draws any of these under a read-only policy offers an edit
    /// to an application that has no save beneath it. The press lands in the
    /// in-memory document, shows as though it took, and is gone at the next
    /// selection — and in a store listing that says the application never
    /// writes, the control is on screen saying otherwise.
    fn writing_controls() -> [&'static str; 4] {
        [
            tr("Add"),
            tr("add a key"),
            tr("add a comment at the end"),
            super::REMOVE,
        ]
    }

    #[test]
    fn a_sealed_document_offers_nothing_that_writes() {
        let mut doc = parsed();
        let words = rendered_text(&mut doc, &ReadOnly::new());

        for offer in writing_controls() {
            assert!(
                !words.iter().any(|w| w == offer),
                "a sealed tree offered {offer:?}"
            );
        }
    }

    /// The other half, so that the test above cannot pass by rendering
    /// nothing: the default policy still offers every one of them.
    #[test]
    fn a_document_that_is_not_sealed_still_offers_them() {
        let mut doc = parsed();
        let words = rendered_text(&mut doc, &());

        for offer in writing_controls() {
            assert!(
                words.iter().any(|w| w == offer),
                "an open tree did not offer {offer:?}"
            );
        }
    }

    /// Every type the tree renders, and every place a comment can sit.
    ///
    /// The conformance corpus tests the format rather than TOML's type space,
    /// so it carries no array of tables, array, boolean, float, or datetime.
    /// Those renderers have nothing else to exercise them.
    const EVERY_TYPE: &str = r#"# a document comment
slipcase_version = "1.0"   # the version

[payload]
file = "report.pdf"

[types]
text = "a string"
count = 44
ratio = 1.5
flag = true
offset_date_time = 1979-05-27T07:32:00Z
local_date_time = 1979-05-27T07:32:00
local_date = 1979-05-27
local_time = 07:32:00
list = [1, 2, 3]
inline = { a = 1, b = "two" }
# above a dotted key
dotted.key = "reached by a dot"

[[runs]]
id = 1

[[runs]]
id = 2

# a comment attached to nothing
"#;

    fn parsed() -> DocumentMut {
        EVERY_TYPE.parse().expect("the fixture is valid TOML")
    }

    /// Renders headlessly, which is enough to reach every arm and to fail on a
    /// panic in any of them.
    #[test]
    fn every_toml_type_renders() {
        let mut doc = parsed();
        egui::__run_test_ui(|ui| {
            render(ui, &mut doc, &());
        });
    }

    /// Catches a float field that rewrites what it is shown: a `nan` opening
    /// as `inf`, or a writer's underscores and exponent lost, before anybody
    /// has touched the row.
    #[test]
    fn drawing_a_float_leaves_it_as_written() {
        let written = "a = nan  # beside\nb = 1_234.5\nc = 6.022e23\nd = -inf\n";
        let mut doc: DocumentMut = written.parse().expect("valid TOML");
        for _ in 0..2 {
            egui::__run_test_ui(|ui| {
                render(ui, &mut doc, &());
            });
        }
        assert_eq!(doc.to_string(), written);
    }

    /// Catches a float field that saves something other than what was typed:
    /// a spelling normalised away, a whole number refused, or text that is not
    /// a float taken as one.
    #[test]
    fn a_typed_float_is_saved_as_typed() {
        let read = |s: &str| super::parse_float(s).map(|v| v.to_string());

        assert_eq!(read("nan").as_deref(), Some("nan"));
        assert_eq!(read("-inf").as_deref(), Some("-inf"));
        assert_eq!(read("1_000.5").as_deref(), Some("1_000.5"));
        assert_eq!(read("6.022e23").as_deref(), Some("6.022e23"));
        assert_eq!(read("2").as_deref(), Some("2.0"));

        assert_eq!(read("true"), None);
        assert_eq!(read("\"1.5\""), None);
        assert_eq!(read("1.5.2"), None);
        assert_eq!(read(""), None);
    }

    /// TOML wants two digits in an hour. A field a person types into should
    /// not, so the one repair with a single reading is made and no other.
    #[test]
    fn an_hour_without_its_leading_zero_is_still_a_time() {
        let read = |s: &str| super::parse_datetime(s).map(|d| d.to_string());

        assert_eq!(read("9:00").as_deref(), Some("09:00"));
        assert_eq!(read("9:00:00").as_deref(), Some("09:00:00"));
        assert_eq!(
            read("2026-08-21T9:00:00").as_deref(),
            Some("2026-08-21T09:00:00")
        );

        // Already a time, and untouched.
        assert_eq!(read("19:00").as_deref(), Some("19:00"));
        assert_eq!(read("2026-08-21").as_deref(), Some("2026-08-21"));

        // Guessing at these would be guessing.
        assert_eq!(read("18.00.00"), None);
        assert_eq!(read("1800"), None);
        assert_eq!(read("9"), None);
        assert_eq!(read("abc:def"), None);
        assert_eq!(read(""), None);
    }

    /// The mark on the button that removes a key is one the fonts can draw.
    ///
    /// A glyph they cannot draw comes out as a replacement box, and an empty
    /// square beside rows carrying real checkboxes reads as one. That is how
    /// the first version of this button came to be pressed by somebody who
    /// thought it toggled something.
    ///
    /// Uses a real context rather than `__run_test_ui`, which loads no fonts at
    /// all and would report every glyph missing, including the ones that work.
    #[test]
    fn the_remove_button_has_a_glyph_the_fonts_can_draw() {
        let ctx = egui::Context::default();
        ctx.run_ui(egui::RawInput::default(), |_| {})
            .drop_without_applying_deltas();

        let font = egui::FontId::proportional(14.0);
        assert!(
            ctx.fonts_mut(|f| f.has_glyphs(&font, super::REMOVE)),
            "the fonts cannot draw {:?}, so it would come out as a box",
            super::REMOVE
        );
    }

    /// A row stays inside the width it was given.
    ///
    /// It did not once: an integer aligned against everything left in the row
    /// put the number at the window's edge and the button that removes it past
    /// that, off the end, and the tree overflowed the width it was handed.
    /// Measured rather than looked at, because nothing here can look.
    #[test]
    fn an_integer_stays_beside_its_key() {
        let doc: DocumentMut = "pages = 44\n".parse().expect("valid TOML");
        let mut doc = doc;

        let mut content = 0.0;
        egui::__run_test_ui(|ui| {
            ui.set_max_width(900.0);
            render(ui, &mut doc, &());
            content = ui.min_rect().width();
        });

        // The row is a key column, a number column, and a button. Anything near
        // the full 900 means the number was pushed against the edge.
        assert!(
            content < 600.0,
            "the tree spread to {content:.0} of 900 available"
        );
    }

    /// A long comment does not push the control that removes a key past the
    /// width the row was given.
    ///
    /// Without the cap in `row`, a comment took every point left in the row and
    /// the remove button was laid out beyond the right edge — off the window,
    /// and reachable only by widening it. Found on Apple silicon by zooming,
    /// which shrinks the points a row has; then reproduced at 1x with a
    /// one-line comment, so it is nothing to do with zoom or with the machine.
    ///
    /// **Asked of the button's own position, and it has to be.** The obvious
    /// measurement — the width the tree reports — cannot see this: egui holds
    /// `min_rect` to the maximum it was given, so it reads the same whether the
    /// button landed inside the row or a hundred points past the end of it.
    /// Written that way first, this test passed with the fix deliberately
    /// removed. So it goes through the shapes egui actually emitted and finds
    /// the one drawing the wastebasket.
    ///
    /// **Run at four scales, and that is what answers the `@2x` question.**
    /// `pixels_per_point` is `native_scale × zoom_factor`, so a Retina display
    /// at 2 and this display zoomed to 2 are the same number and the same
    /// rasterisation and layout path. This was carried as needing a
    /// high-density display nobody had; what it needed was a scale, and a
    /// scale is something a test can set. Glyph
    /// metrics do round differently at each — 888.6 points at 1 against 889.3
    /// at 3 — which is exactly the drift that could push a borderline row over
    /// the edge, and is why this asserts at each rather than at one.
    #[test]
    fn a_long_comment_leaves_room_for_the_remove_button() {
        for ppp in [1.0_f32, 1.5, 2.0, 3.0] {
            at_scale(ppp);
        }
    }

    /// The body of the test above, at one `pixels_per_point`.
    fn at_scale(ppp: f32) {
        const WIDTH: f32 = 900.0;

        let long = "x".repeat(400);
        let mut doc: DocumentMut = format!("# {long}\ntitle = \"t\"\n")
            .parse()
            .expect("valid TOML");

        let ctx = egui::Context::default();
        ctx.set_pixels_per_point(ppp);
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(WIDTH, 2000.0),
            )),
            ..Default::default()
        };

        let mut output = ctx.run_ui(input, |ui| {
            ui.set_max_width(WIDTH);
            render(ui, &mut doc, &());
        });
        // The shapes are what this is about; the texture deltas belong to a
        // painter there is not one of here, and egui panics if they are dropped
        // unhandled rather than discarded on purpose.
        let shapes = std::mem::take(&mut output.shapes);
        output.drop_without_applying_deltas();

        let mut found = None;
        for clipped in &shapes {
            if let egui::Shape::Text(text) = &clipped.shape {
                if text.galley.text().contains(super::REMOVE) {
                    let right = text.pos.x + text.galley.size().x;
                    found = Some(found.map_or(right, |r: f32| r.max(right)));
                }
            }
        }

        // Two shapes of the same failure, and the defect produces the first:
        // laid out past the edge, egui culls the glyph rather than drawing it
        // somewhere unreachable, so "not found" is the finding and not a broken
        // precondition. Both are spelled out because a reader of the failure
        // should not have to know that to understand it.
        match found {
            None => panic!(
                "at {ppp}x the remove button was not drawn at all — laid out past \
                 the {WIDTH:.0} points the row was given, so egui culled it. That \
                 is the defect: a control the window offers no way to reach."
            ),
            Some(right) => assert!(
                right <= WIDTH,
                "at {ppp}x the remove button reaches {right:.0} of {WIDTH:.0} \
                 available, so the comment took the room it needed"
            ),
        }
    }

    /// Document order is preserved and never sorted. Authoring order
    /// carries intent, and this fails if anything starts sorting.
    #[test]
    fn document_order_is_preserved() {
        let doc = parsed();
        let order: Vec<&str> = doc.as_table().iter().map(|(k, _)| k).collect();
        assert_eq!(order, ["slipcase_version", "payload", "types", "runs"]);
    }

    /// A comment above a key shares its decor with blank lines and indentation,
    /// and only the comment is wanted.
    #[test]
    fn a_comment_above_a_key_is_found_and_blank_lines_are_not() {
        let doc = parsed();
        let key = doc.as_table().key("slipcase_version").expect("the key");
        assert_eq!(comments_before(key.leaf_decor()), ["a document comment"]);
    }

    /// A comment after the value on the same line sits in the value's suffix
    /// rather than in the next key's prefix.
    #[test]
    fn a_comment_after_a_value_is_found() {
        let doc = parsed();
        let v = doc.as_table()["slipcase_version"]
            .as_value()
            .expect("a value");
        assert_eq!(comment_beside(v.decor()).as_deref(), Some("the version"));
    }

    /// A comment after the last item attaches to no key, so no row can carry
    /// it. It is shown unattached rather than dropped.
    #[test]
    fn a_comment_after_the_last_item_attaches_to_nothing() {
        let doc = parsed();
        assert_eq!(trailing_comments(&doc), ["a comment attached to nothing"]);
    }

    /// A comment above a dotted key attaches to the leaf segment rather than
    /// to the table the dot implies, so it shows beside `key` and not beside
    /// `dotted`. Dotted keys are ordinary in a `Cargo.toml`, so this is not an edge.
    #[test]
    fn a_comment_above_a_dotted_key_attaches_to_its_leaf() {
        let doc = parsed();
        let types = doc.as_table()["types"].as_table().expect("a table");

        let outer = types.key("dotted").expect("the segment the dot implies");
        assert_eq!(comments_before(outer.leaf_decor()), Vec::<String>::new());

        let implied = types["dotted"].as_table().expect("the implied table");
        let leaf = implied.key("key").expect("the leaf segment");
        assert_eq!(comments_before(leaf.leaf_decor()), ["above a dotted key"]);
    }

    /// One frame at 900 points wide: every text drawn, with where, and what
    /// `render` returned. Events are what the frame receives, so a test can
    /// click.
    fn frame(
        ctx: &egui::Context,
        doc: &mut DocumentMut,
        events: Vec<egui::Event>,
    ) -> (Vec<(String, egui::Rect)>, Option<Vec<String>>) {
        // Tall enough for every section of `large` open at once: egui culls a
        // shape past the screen, and a count of drawn rows would otherwise
        // be a count of the screen.
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(900.0, 40_000.0),
            )),
            events,
            ..Default::default()
        };
        let mut selected = None;
        let mut output = ctx.run_ui(input, |ui| {
            ui.set_max_width(900.0);
            selected = render(ui, doc, &());
        });
        let shapes = std::mem::take(&mut output.shapes);
        output.drop_without_applying_deltas();
        let mut texts = Vec::new();
        for clipped in &shapes {
            if let egui::Shape::Text(t) = &clipped.shape {
                let rect = egui::Rect::from_min_size(t.pos, t.galley.size());
                texts.push((t.galley.text().to_owned(), rect));
            }
        }
        (texts, selected)
    }

    fn large() -> DocumentMut {
        use std::fmt::Write as _;
        let mut text = String::new();
        for i in 0..=super::OPEN_ALL_UP_TO {
            writeln!(text, "[t{i}]\nleaf = 1").expect("writing to a String");
        }
        text.parse().expect("valid TOML")
    }

    /// A context whose sections open and close at once. egui animates a
    /// section over a tenth of a second of its own clock, which a headless
    /// frame does not advance, so the frame after a request would otherwise
    /// draw the body at an openness of zero, which is not at all.
    fn instant() -> egui::Context {
        let ctx = egui::Context::default();
        ctx.all_styles_mut(|s| s.animation_time = 0.0);
        ctx
    }

    /// A document over the threshold starts with every section closed, and
    /// one under it starts with every section open.
    ///
    /// Catches the threshold being ignored in either direction: a large
    /// document drawing every row, which is the wall this exists to avoid,
    /// or a small one hiding its rows behind headers somebody has to open.
    #[test]
    fn a_large_document_starts_closed_and_a_small_one_open() {
        let ctx = instant();
        let (texts, _) = frame(&ctx, &mut large(), Vec::new());
        assert!(
            texts.iter().any(|(t, _)| t == "t0"),
            "the headers are drawn"
        );
        assert!(
            !texts.iter().any(|(t, _)| t == "leaf"),
            "a row inside a closed section was drawn"
        );

        let ctx = instant();
        let (texts, _) = frame(&ctx, &mut parsed(), Vec::new());
        assert!(
            texts.iter().any(|(t, _)| t == "count"),
            "a row inside an open section"
        );
    }

    /// `open_all` opens every section on the next frame and closes them on
    /// the one after, and does nothing further: it is a request, not a
    /// setting, so a section closed by hand afterwards stays closed.
    #[test]
    fn open_all_is_a_request_the_next_frame_consumes() {
        let ctx = instant();
        let mut doc = large();
        frame(&ctx, &mut doc, Vec::new());

        super::open_all(&ctx, true);
        let (texts, _) = frame(&ctx, &mut doc, Vec::new());
        let leaves = texts.iter().filter(|(t, _)| t == "leaf").count();
        assert_eq!(leaves, super::OPEN_ALL_UP_TO + 1, "every section opened");

        super::open_all(&ctx, false);
        let (texts, _) = frame(&ctx, &mut doc, Vec::new());
        assert!(
            !texts.iter().any(|(t, _)| t == "leaf"),
            "every section closed"
        );

        // Consumed: a further frame with no request changes nothing.
        let (texts, _) = frame(&ctx, &mut doc, Vec::new());
        assert!(!texts.iter().any(|(t, _)| t == "leaf"));
    }

    /// Clicking into a row's key field selects that row: `render` returns
    /// its path, and nothing is selected before the click.
    ///
    /// Catches the selection being stale, which the clear-then-set in
    /// `render` exists for, and the path being wrong, which the test asks by
    /// clicking the second of two rows.
    #[test]
    fn the_row_with_focus_is_the_selection() {
        let ctx = egui::Context::default();
        let mut doc: DocumentMut = "first = 1\nsecond = \"two\"\n".parse().expect("valid TOML");
        let (texts, selected) = frame(&ctx, &mut doc, Vec::new());
        assert_eq!(selected, None, "nothing has focus before a click");

        let (_, rect) = texts
            .iter()
            .find(|(t, _)| t == "second")
            .expect("the key field shows its name");
        let pos = rect.center();
        let click = vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ];
        frame(&ctx, &mut doc, click);
        let (_, selected) = frame(&ctx, &mut doc, Vec::new());
        assert_eq!(selected.as_deref(), Some(&["second".to_owned()][..]));
    }

    /// A comment edited in its field reaches the document when the field is
    /// left, and not before: it commits on blur like a key's name, so the
    /// document changes once and the history holds one step.
    #[test]
    fn a_comment_reaches_the_document_when_its_field_is_left() {
        let ctx = instant();
        let mut doc: DocumentMut = "# above\na = 1\n".parse().expect("valid TOML");
        let id = super::slot_id(&["a".to_owned()], "above", 0);
        ctx.memory_mut(|m| m.request_focus(id));
        frame(&ctx, &mut doc, vec![egui::Event::Text(", more".to_owned())]);
        assert_eq!(
            doc.to_string(),
            "# above\na = 1\n",
            "not committed while focused"
        );

        let escape = egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        frame(&ctx, &mut doc, vec![escape]);
        assert_eq!(doc.to_string(), "# above, more\na = 1\n");
    }

    /// Asking for a comment above a row adds an empty line there and puts
    /// the cursor in it, so that the next keystroke lands in the comment.
    #[test]
    fn adding_a_comment_above_makes_an_empty_line_with_the_cursor_in_it() {
        let ctx = instant();
        let mut doc: DocumentMut = "a = 1\n".parse().expect("valid TOML");
        let path = vec!["a".to_owned()];
        ctx.run_ui(egui::RawInput::default(), |ui| {
            let mut key = doc.as_table_mut().key_mut("a").unwrap();
            super::add_comment_above(ui, &path, key.leaf_decor_mut());
        })
        .drop_without_applying_deltas();
        assert_eq!(doc.to_string(), "#\na = 1\n");
        assert!(ctx.memory(|m| m.has_focus(super::slot_id(&path, "above", 0))));
    }

    /// An array is a section whose elements are rows named by their index,
    /// each with the widget its kind gets, and a nested inline table or array
    /// inside it is a section of its own. Until 2026-09-07 an array was a
    /// leaf showing its text, and this fails if it goes back to that.
    #[test]
    fn an_array_renders_its_elements_as_rows() {
        let ctx = instant();
        let mut doc: DocumentMut = "list = [1, \"two\", { a = 3 }, [4]]\n"
            .parse()
            .expect("valid TOML");
        let (texts, _) = frame(&ctx, &mut doc, Vec::new());
        let texts: Vec<&str> = texts.iter().map(|(t, _)| t.as_str()).collect();
        for expected in ["list", "[0]", "[1]", "two", "[2]", "a", "[3]"] {
            assert!(
                texts.contains(&expected),
                "{expected} not drawn in {texts:?}"
            );
        }
        assert!(
            !texts.iter().any(|t| t.starts_with('[') && t.contains(',')),
            "the array was drawn as its text: {texts:?}"
        );
    }

    /// Every row says what kind it holds, in the words a picker uses, which
    /// is where the four datetime shapes are told apart on screen.
    #[test]
    fn every_row_names_its_kind() {
        let ctx = instant();
        let mut doc = parsed();
        let (texts, _) = frame(&ctx, &mut doc, Vec::new());
        let texts: Vec<&str> = texts.iter().map(|(t, _)| t.as_str()).collect();
        for kind in Kind::ALL {
            assert!(texts.contains(&kind.label()), "{} not drawn", kind.label());
        }
    }
}
