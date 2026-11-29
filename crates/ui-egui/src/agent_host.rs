#![cfg_attr(target_arch = "wasm32", allow(dead_code, unused_imports))]
//! What وكيل (the AI Agent pane, [`crate::agent_ui`]) may do in وثيقة: a chosen set of the
//! automation tools (`pdfcraft-automation`, the same ones `pdfcraft-cli` and MCP run), run on the
//! document shown in this window, its instructions, and making a whole turn one Undo step.

use serde_json::{Value, json};

use crate::agent_ui::{Pal, l};

pub(crate) type App = crate::PdfCraftApp;

/// Whether the interface is Arabic.
pub(crate) fn arabic(_app: &App, _ctx: &egui::Context) -> bool {
    crate::i18n::current().code() == "ar"
}

pub(crate) fn pal(ctx: &egui::Context) -> Pal {
    let t = crate::theme::Tokens::get(ctx);
    Pal {
        text: t.text,
        text_dim: t.text_muted,
        text_disabled: t.text_faint,
        accent: t.accent,
        on_accent: t.accent_text,
        accent_text: t.accent,
        bubble: t.accent_soft,
        panel: t.pasteboard,
        border: t.border,
    }
}

pub(crate) fn regular(size: f32) -> egui::FontId {
    crate::theme::regular(size)
}

pub(crate) fn semibold(size: f32) -> egui::FontId {
    crate::theme::semibold(size)
}

pub(crate) fn has_document(app: &App) -> bool {
    app.active_ids().is_some()
}

/// Where the document's undo history stood when a turn began.
pub(crate) type Mark = pdfcraft_engine::UndoMark;

/// What the agent remembers between the tool calls of one turn.
#[derive(Default)]
pub(crate) struct Turn {}

/// Start a turn: everything it changes in the shown document becomes one Undo step.
pub(crate) fn begin_turn(app: &mut App) -> Option<Mark> {
    let (_, id) = app.active_ids()?;
    app.session.undo_mark(id)
}

pub(crate) fn end_turn(app: &mut App, mark: Mark, _label: &str) {
    app.session.squash_undo_since(&mark);
}

#[cfg(not(target_arch = "wasm32"))]
/// The automation tools the agent gets: reading, comments, pages, text, forms, bookmarks, links
/// and stamps on the shown document. Opening, saving, printing, signing, security, scripts and
/// anything that reads or writes other files stay with the person.
const TOOLS: &[&str] = &[
    "doc_info",
    "text_extract",
    "text_find",
    "text_word_count",
    "text_paragraphs",
    "text_edit",
    "comment_list",
    "comment_add",
    "comment_reply",
    "comment_set_status",
    "comment_edit",
    "comment_delete",
    "page_rotate",
    "page_delete",
    "page_move",
    "page_insert_blank",
    "page_duplicate",
    "page_number",
    "page_add_text",
    "bookmark_list",
    "bookmark_add",
    "bookmark_rename",
    "bookmark_delete",
    "form_fields",
    "form_fill",
    "link_list",
    "link_add",
    "doc_watermark",
    "doc_header_footer",
    "doc_set_info",
];

#[cfg(not(target_arch = "wasm32"))]
/// Arguments the agent never passes: the document is the shown one, and files are the person's.
const HIDDEN: &[&str] = &["doc", "file", "file_page", "out", "open", "password"];

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn specs() -> Vec<crate::agent::types::ToolSpec> {
    pdfcraft_automation::tools()
        .into_iter()
        .filter(|d| TOOLS.contains(&d.name))
        .map(|d| {
            let mut schema = d.input_schema.clone();
            if let Some(props) = schema.get_mut("properties").and_then(Value::as_object_mut) {
                for k in HIDDEN {
                    props.remove(*k);
                }
            }
            if let Some(req) = schema.get_mut("required").and_then(Value::as_array_mut) {
                req.retain(|r| r.as_str().is_none_or(|r| !HIDDEN.contains(&r)));
            }
            crate::agent::types::ToolSpec { name: d.name.into(), description: d.description.into(), schema }
        })
        .collect()
}

#[cfg(not(target_arch = "wasm32"))]
/// Run tool `name` on the document shown in this window.
pub(crate) fn call_tool(app: &mut App, _ctx: &egui::Context, _turn: &mut Turn, name: &str, input: &Value) -> Result<String, String> {
    if !TOOLS.contains(&name) {
        return Err(format!("unknown tool `{name}`"));
    }
    let Some((_, id)) = app.active_ids() else { return Err("no document is open".into()) };
    let mut input = if input.is_object() { input.clone() } else { json!({}) };
    if let Some(o) = input.as_object_mut() {
        for k in HIDDEN {
            o.remove(*k);
        }
        o.insert("doc".into(), json!(id.0));
        // Comments and replies the agent writes say who wrote them.
        if matches!(name, "comment_add" | "comment_reply" | "comment_set_status") {
            o.insert("author".into(), json!(crate::agent_ui::title()));
        }
    }
    // The tools run on the window's own session, then hand it back with their changes.
    let before = app.session.get(id).map(|d| d.edit_generation());
    let mut auto = pdfcraft_automation::Automation::from_session(std::mem::take(&mut app.session));
    let r = auto.call(name, &input);
    app.session = auto.into_session();
    // An edit shows at once: the page rasters, comments and panels are read again.
    if let Some(info) = app.session.get(id).filter(|d| Some(d.edit_generation()) != before).map(|d| d.info.clone()) {
        if let Some(view) = app.views.iter_mut().find(|v| v.id == id) {
            view.document_changed(&info);
        }
        if let Some(ctx) = &app.ctx {
            ctx.request_repaint();
        }
    }
    let content = r.map_err(|e| e.to_string())?;
    let text: Vec<String> = content
        .into_iter()
        .filter_map(|c| match c {
            pdfcraft_automation::Content::Json(v) => Some(v.to_string()),
            pdfcraft_automation::Content::Png { .. } => None,
        })
        .collect();
    Ok(text.join("\n"))
}

/// The model's instructions: who it is, what it may do, and what the person is looking at.
pub(crate) fn system_prompt(app: &App) -> String {
    let doc = app.active_ids().and_then(|(_, id)| app.session.get(id));
    let state = match doc {
        Some(d) => format!(
            "The person is looking at \"{}\", a PDF of {} pages{}.",
            d.name,
            d.info.pages.len(),
            if d.editable() { "" } else { " that can't be edited (it is protected or still opening)" }
        ),
        None => "No document is open.".to_string(),
    };
    format!(
        "You are وكيل (Wakeel), the AI agent inside وثيقة (Wathiqa), an Arabic-first PDF app like Acrobat. {state} Your tools \
         work on that document live: every change happens in their window while they watch.\n\
         \n\
         Quality comes first. Work the way a careful professional editor and analyst would.\n\
         - Read before you answer or change anything: doc_info for the outline, pages and fields; text_extract (pages) for the \
         text; text_find to locate a phrase. Base every answer on the document's own text, not on guesses; when you \
         quote or summarize, say which pages it comes from. If the text can't be read (a scan without OCR), say so.\n\
         - Summaries and answers go in the chat, in the person's language: clear, structured, and short. Don't change the \
         document to answer a question.\n\
         - Comments: comment_add marks text with a highlight, underline or strikeout (type, page, find the exact phrase as \
         it appears in the text, all true for every occurrence on the page) or adds a sticky note (type note, page, at, \
         contents). Put a note where it belongs: text_find the heading or sentence it is about, and use the top-left of \
         that match's first rect as at. Keep comments short and useful.\n\
         - Pages: page_rotate, page_delete, page_move, page_insert_blank, page_duplicate (pages are 1-based). Page \
         numbers, headers and footers, watermarks and text stamps: page_number, doc_header_footer, doc_watermark, \
         page_add_text (these can only write Western European letters for now: when Arabic is refused, tell the person \
         plainly and ask before using English or Latin text instead). Forms: form_fields, then form_fill with the fields' exact names. text_paragraphs and text_edit \
         change the document's own text.\n\
         - Never delete pages, comments or text the person didn't ask to remove. Don't open, save, print, sign or protect: \
         the person does that. Everything you do in one turn is one Undo step.\n\
         \n\
         When you're done, reply in the person's language. After a change, one to three short sentences: what you changed \
         and where (pages). Only describe changes your tool calls actually made. In Arabic, write Modern Standard Arabic."
    )
}

/// A tool call as one short line.
pub(crate) fn step_label(_app: &App, name: &str, input: &Value) -> String {
    let pages = || {
        input
            .get("page")
            .and_then(Value::as_i64)
            .map(|p| format!(" {} {p}", l("صفحة", "page")))
            .or_else(|| input.get("pages").map(|p| format!(" {p}")))
            .unwrap_or_default()
    };
    match name {
        "doc_info" => l("فحص المستند", "Inspecting the document").into(),
        "text_extract" => format!("{}{}", l("قراءة النص", "Reading the text"), pages()),
        "text_find" => format!("{} «{}»", l("بحث عن", "Finding"), input.get("query").and_then(Value::as_str).unwrap_or("")),
        "text_word_count" => l("عدّ الكلمات", "Counting words").into(),
        "text_paragraphs" => format!("{}{}", l("قراءة الفقرات", "Reading paragraphs"), pages()),
        "text_edit" => format!("{}{}", l("تحرير النص", "Editing text"), pages()),
        "comment_list" => l("قراءة التعليقات", "Reading comments").into(),
        "comment_add" => {
            let kind = input.get("type").and_then(Value::as_str).unwrap_or("");
            let what = match kind {
                "highlight" => l("تظليل", "Highlighting"),
                "underline" => l("تسطير", "Underlining"),
                "strikeout" => l("شطب", "Striking out"),
                _ => l("إضافة تعليق", "Adding a comment"),
            };
            format!("{what}{}", pages())
        }
        "comment_reply" => l("الرد على تعليق", "Replying to a comment").into(),
        "comment_set_status" | "comment_edit" => l("تعديل تعليق", "Editing a comment").into(),
        "comment_delete" => l("حذف تعليق", "Deleting a comment").into(),
        "page_rotate" => format!("{}{}", l("تدوير الصفحات", "Rotating pages"), pages()),
        "page_delete" => format!("{}{}", l("حذف الصفحات", "Deleting pages"), pages()),
        "page_move" => format!("{}{}", l("نقل الصفحات", "Moving pages"), pages()),
        "page_insert_blank" => l("إدراج صفحة فارغة", "Inserting a blank page").into(),
        "page_duplicate" => format!("{}{}", l("تكرار الصفحات", "Duplicating pages"), pages()),
        "page_number" => l("ترقيم الصفحات", "Numbering pages").into(),
        "page_add_text" => format!("{}{}", l("إضافة نص", "Adding text"), pages()),
        "bookmark_list" => l("قراءة الإشارات المرجعية", "Reading bookmarks").into(),
        "bookmark_add" | "bookmark_rename" | "bookmark_delete" => l("تعديل الإشارات المرجعية", "Editing bookmarks").into(),
        "form_fields" => l("قراءة حقول النموذج", "Reading form fields").into(),
        "form_fill" => l("تعبئة النموذج", "Filling in the form").into(),
        "link_list" | "link_add" => l("الروابط", "Links").into(),
        "doc_watermark" => l("إضافة علامة مائية", "Adding a watermark").into(),
        "doc_header_footer" => l("رأس الصفحة وتذييلها", "Header and footer").into(),
        "doc_set_info" => l("خصائص المستند", "Document properties").into(),
        other => other.into(),
    }
}

/// What the agent does, under its greeting.
pub(crate) fn welcome() -> &'static str {
    l(
        "اسألني عن هذا المستند أو اطلب مني تعديله: ألخّصه وأجيب عن أسئلتك عنه، وأظلّل وأعلّق، وأرتّب الصفحات وأرقّمها وأعبّئ النماذج أمامك. يمكنك التراجع عن كل ما أفعله بضغطة واحدة.",
        "Ask me about this document or to change it: I summarize it and answer your questions, highlight and comment, arrange and number pages and fill in forms as you watch. One Undo takes back everything I did.",
    )
}

/// The suggestions shown on an empty chat: label and request.
pub(crate) fn suggestions() -> [(&'static str, &'static str); 5] {
    [
        (l("لخّص المستند", "Summarize it"), l("لخّص هذا المستند في نقاط واضحة.", "Summarize this document in clear points.")),
        (l("أهم النقاط", "Key points"), l("ظلّل أهم الجمل في المستند.", "Highlight the most important sentences in the document.")),
        (l("اسأل عن المستند", "Ask about it"), l("ما أهم المواعيد والأرقام في هذا المستند؟", "What are the key dates and numbers in this document?")),
        (l("رقّم الصفحات", "Number the pages"), l("أضف أرقام الصفحات في أسفل كل صفحة.", "Add page numbers at the bottom of every page.")),
        (l("علامة مائية", "Watermark"), l("أضف علامة مائية «مسودة» على كل الصفحات.", "Add a DRAFT watermark to every page.")),
    ]
}

/// The pane at the window's side, while it is open.
pub(crate) fn panel(app: &mut App, ui: &mut egui::Ui) {
    if !app.agent.open {
        return;
    }
    let t = crate::theme::Tokens::get(ui.ctx());
    let max = (ui.available_width() / 2.0).max(320.0);
    egui::Panel::right("agent_pane")
        .resizable(true)
        .default_size(360.0)
        .min_size(280.0)
        .max_size(max)
        .frame(egui::Frame::NONE.fill(t.panel).inner_margin(egui::Margin::same(10)).stroke(egui::Stroke::new(1.0, t.divider)))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(crate::agent_ui::title()).font(crate::theme::semibold(16.0)));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if crate::widgets::icons::button(ui, "x", 24.0, false, l("إغلاق", "Close")).clicked() {
                        app.agent.open = false;
                    }
                });
            });
            ui.add_space(6.0);
            crate::agent_ui::pane(app, ui);
        });
}

/// The mode bar's وكيل button: a sparkle and the pane's name, filled while the pane is open.
pub(crate) fn button(app: &mut App, ui: &mut egui::Ui) {
    let t = crate::theme::Tokens::get(ui.ctx());
    let label = crate::agent_ui::title();
    let galley = ui.painter().layout_no_wrap(label.to_string(), crate::theme::semibold(13.0), t.text);
    let size = egui::vec2(galley.size().x + 40.0, 30.0);
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    let fill = if app.agent.open {
        t.selected
    } else if resp.hovered() {
        t.hover
    } else {
        t.chrome
    };
    ui.painter().rect(rect, egui::CornerRadius::same(15), fill, egui::Stroke::new(1.0, t.accent), egui::StrokeKind::Inside);
    let icon = egui::Rect::from_center_size(egui::pos2(rect.min.x + 18.0, rect.center().y), egui::vec2(16.0, 16.0));
    crate::widgets::icons::paint(ui, icon, "sparkles", 16.0, t.accent);
    ui.painter().galley(egui::pos2(rect.min.x + 30.0, rect.center().y - galley.size().y / 2.0), galley, t.text);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    if resp.clicked() {
        crate::agent_ui::toggle(app, None);
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    #[test]
    fn the_agent_sees_its_tools_and_only_the_shown_document() {
        let specs = specs();
        let names: Vec<&str> = specs.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names.len(), TOOLS.len(), "{names:?}");
        for s in &specs {
            let props = s.schema.get("properties");
            for k in HIDDEN {
                assert!(props.and_then(|p| p.get(*k)).is_none(), "{} still takes {k}", s.name);
            }
            let req = s.schema.get("required").and_then(Value::as_array).cloned().unwrap_or_default();
            assert!(!req.iter().any(|r| r == "doc"), "{} still needs a doc", s.name);
        }
    }

    #[test]
    fn no_file_or_signing_tool_is_offered() {
        for t in ["doc_save", "doc_open", "doc_close", "doc_print", "sign_document", "doc_protect", "js_run", "command_run", "page_extract"] {
            assert!(!TOOLS.contains(&t), "{t}");
        }
    }
}
