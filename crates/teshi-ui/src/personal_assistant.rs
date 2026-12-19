//! Project-independent assistant window. The host owns auth and the IME composer.
use gpui::{
    Context, FontWeight, Image, ImageFormat, InteractiveElement, IntoElement, MouseButton,
    ObjectFit, ParentElement, Render, ScrollHandle, StatefulInteractiveElement, Styled,
    StyledImage, Window, div, img, prelude::FluentBuilder, px, rgb,
};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::Arc,
};

use crate::BackendFuture;

/// Browser adapter. Never interpret model-provided text as an arbitrary URL.
pub trait AssistantBackend {
    fn action(&self, action: Value);
    fn image(&self, id: String) -> BackendFuture<Vec<u8>>;
}

const INK: u32 = 0x1a3433;
const DIM: u32 = 0x58716b;
const ACCENT: u32 = 0x006858;
const MINT: u32 = 0xdff1e9;
const CANVAS: u32 = 0xf6f8f6;
const RULE: u32 = 0xdce5e1;
const COMPOSER_HEIGHT: f32 = 146.;

fn image_ids(content: &str) -> impl Iterator<Item = &str> {
    content.split("teshi-image://").skip(1).filter_map(|part| {
        let end = part
            .find(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '.' | '_' | '-'))
            .unwrap_or(part.len());
        let id = &part[..end];
        let (name, ext) = id.rsplit_once('.')?;
        (!name.is_empty()
            && !name.contains('.')
            && id.len() <= 128
            && matches!(ext, "png" | "jpg" | "jpeg" | "gif" | "webp"))
        .then_some(id)
    })
}
fn message_text(text: &str) -> String {
    text.lines()
        .filter(|line| {
            let s = line.trim();
            !(s.starts_with("![")
                && s.ends_with(')')
                && s.contains("](teshi-image://")
                && image_ids(s).next().is_some())
        })
        .collect::<Vec<_>>()
        .join("\n")
}
fn label(session: &Value) -> String {
    session["alias"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| session["title"].as_str())
        .or_else(|| session["id"].as_str())
        .unwrap_or("总管")
        .to_owned()
}
fn rows<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value[key].as_array().map_or(&[], Vec::as_slice)
}
fn active(s: &Value) -> bool {
    matches!(
        s["status"].as_str(),
        Some(
            "connecting"
                | "running"
                | "waiting_for_host_tool"
                | "waiting_for_permission"
                | "waiting_for_file_approval"
        )
    )
}
fn button(text: String, bg: u32, fg: u32) -> gpui::Div {
    div()
        .px(px(12.))
        .py(px(6.))
        .text_sm()
        .rounded(px(7.))
        .cursor_pointer()
        .bg(rgb(bg))
        .text_color(rgb(fg))
        .child(text)
}

/// A live coordinator conversation with optional project focus and inline decisions.
pub struct PersonalAssistantShell {
    backend: Rc<dyn AssistantBackend>,
    state: Value,
    drawer: bool,
    scroll: ScrollHandle,
    images: HashMap<String, Option<Arc<Image>>>,
    loading: HashSet<String>,
    zoom: Option<Arc<Image>>,
    family: Option<String>,
}
impl PersonalAssistantShell {
    pub fn new(backend: Rc<dyn AssistantBackend>, family: Option<String>) -> Self {
        Self {
            backend,
            state: Value::Null,
            drawer: false,
            scroll: ScrollHandle::new(),
            images: HashMap::new(),
            loading: HashSet::new(),
            zoom: None,
            family,
        }
    }
    pub fn update_state(&mut self, state: Value, cx: &mut Context<Self>) {
        if state == self.state {
            return;
        }
        let changed = state["focus"] != self.state["focus"];
        if changed || self.scroll.max_offset().y + self.scroll.offset().y < px(48.) {
            self.scroll.scroll_to_bottom();
        }
        if changed {
            self.zoom = None;
        }
        self.state = state;
        let ids = rows(&self.state, "messages")
            .iter()
            .flat_map(|m| {
                image_ids(m["content"].as_str().unwrap_or(""))
                    .map(str::to_owned)
                    .chain(
                        rows(m, "image_ids")
                            .iter()
                            .filter_map(Value::as_str)
                            .filter(|id| {
                                image_ids(&format!("teshi-image://{id}")).next() == Some(*id)
                            })
                            .map(str::to_owned),
                    )
            })
            .collect::<HashSet<_>>();
        self.images.retain(|id, _| ids.contains(id));
        for id in ids {
            if self.images.contains_key(&id) || !self.loading.insert(id.clone()) {
                continue;
            }
            let request = self.backend.image(id.clone());
            cx.spawn(async move |this, cx| {
                let result = request.await.ok().map(|bytes| {
                    let format = match id.rsplit_once('.').map(|pair| pair.1) {
                        Some("png") => ImageFormat::Png,
                        Some("gif") => ImageFormat::Gif,
                        Some("webp") => ImageFormat::Webp,
                        _ => ImageFormat::Jpeg,
                    };
                    Arc::new(Image::from_bytes(format, bytes))
                });
                let _ = this.update(cx, |view, cx| {
                    view.loading.remove(&id);
                    view.images.insert(id, result);
                    cx.notify();
                });
            })
            .detach();
        }
        cx.notify();
    }
    fn project(&self, id: &Value) -> String {
        rows(&self.state, "sessions")
            .iter()
            .find(|s| !id.is_null() && s["id"] == *id)
            .map(label)
            .unwrap_or_else(|| "总管".to_owned())
    }
    fn choose(&mut self, id: Value, cx: &mut Context<Self>) {
        self.drawer = false;
        self.backend.action(json!({"op":"focus","session":id}));
        cx.notify();
    }
    fn transcript(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let messages = rows(&self.state, "messages");
        let mut feed = div()
            .id("conversation")
            .track_scroll(&self.scroll)
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .items_center()
            .px(px(16.))
            .py(px(24.))
            .gap(px(16.));
        if messages.is_empty() && self.state["online"] == true {
            feed = feed.child(
                div()
                    .w_full()
                    .max_w(px(740.))
                    .pt(px(44.))
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(
                        div()
                            .text_2xl()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("今天想推进什么？"),
                    )
                    .child(div().text_color(rgb(DIM)).child(
                        "直接说出任务，或输入 @ 选择项目。进度和需要你确认的操作会显示在这里。",
                    )),
            );
        }
        for message in messages {
            let user = message["role"] == "user";
            let text = message["content"].as_str().unwrap_or("");
            let project = self.project(&message["session_id"]);
            let mut card = div()
                .flex()
                .flex_col()
                .flex_none()
                .w_full()
                .max_w(px(740.))
                .gap(px(8.))
                .rounded(px(13.))
                .bg(rgb(if user { MINT } else { 0xffffff }))
                .p(px(16.))
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(ACCENT))
                        .child(if user { "你".to_owned() } else { project }),
                )
                .child(
                    div()
                        .w_full()
                        .line_height(px(24.))
                        .child(message_text(text)),
                );
            let mut seen = HashSet::new();
            for id in
                image_ids(text).chain(rows(message, "image_ids").iter().filter_map(Value::as_str))
            {
                if !seen.insert(id) {
                    continue;
                }
                if let Some(Some(image)) = self.images.get(id) {
                    let image = image.clone();
                    card = card.child(
                        div()
                            .w_full()
                            .h(px(205.))
                            .overflow_hidden()
                            .flex()
                            .justify_center()
                            .cursor_pointer()
                            .child(
                                img(image.clone())
                                    .h(px(205.))
                                    .max_w_full()
                                    .object_fit(ObjectFit::Contain),
                            )
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |view, _, _, cx| {
                                    view.zoom = Some(image.clone());
                                    cx.notify();
                                }),
                            ),
                    );
                } else {
                    card = card.child(if self.loading.contains(id) {
                        "正在读取图片…"
                    } else {
                        "图片不可用"
                    });
                }
            }
            feed = feed.child(card);
        }
        if let Some(text) = self.state["partial_response"]
            .as_str()
            .filter(|s| !s.is_empty())
        {
            feed = feed.child(
                div()
                    .flex_none()
                    .max_w(px(740.))
                    .w_full()
                    .p(px(16.))
                    .text_color(rgb(DIM))
                    .child(text.to_owned()),
            );
        }
        for approval in rows(&self.state, "approvals") {
            let Some(id) = approval["id"].as_u64() else {
                continue;
            };
            let mut actions = div().flex().gap(px(8.));
            for allow in [true, false] {
                let backend = self.backend.clone();
                let (text, bg, fg) = if allow {
                    ("允许", ACCENT, 0xffffff)
                } else {
                    ("拒绝", 0xffffff, INK)
                };
                actions = actions.child(
                    button(text.into(), bg, fg).on_mouse_down(MouseButton::Left, move |_, _, _| {
                        backend.action(json!({"op":"approve","id":id,"allow":allow}))
                    }),
                );
            }
            feed = feed.child(
                div()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap(px(9.))
                    .w_full()
                    .max_w(px(740.))
                    .rounded(px(12.))
                    .p(px(16.))
                    .bg(rgb(0xfff2da))
                    .child(format!(
                        "{}  ·  待审批 #{id}",
                        self.project(&approval["session_id"])
                    ))
                    .child(
                        approval["description"]
                            .as_str()
                            .unwrap_or("需要确认")
                            .to_owned(),
                    )
                    .child(actions),
            );
        }
        feed
    }
}

impl Render for PersonalAssistantShell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut root = div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(CANVAS))
            .text_color(rgb(INK))
            .when_some(self.family.clone(), |el, family| el.font_family(family))
            .pb(px(COMPOSER_HEIGHT));
        if let Some(image) = &self.zoom {
            return root
                .px(px(16.))
                .child(button("关闭预览".into(), MINT, ACCENT))
                .child(
                    div()
                        .w_full()
                        .flex_1()
                        .min_h(px(0.))
                        .overflow_hidden()
                        .flex()
                        .justify_center()
                        .child(
                            img(image.clone())
                                .h((window.viewport_size().height - px(COMPOSER_HEIGHT + 45.))
                                    .max(px(1.)))
                                .max_w_full()
                                .object_fit(ObjectFit::Contain),
                        ),
                )
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|view, _, _, cx| {
                        view.zoom = None;
                        cx.notify();
                    }),
                )
                .into_any_element();
        }
        let sessions = rows(&self.state, "sessions");
        let running = sessions.iter().filter(|s| active(s)).count();
        let approvals = rows(&self.state, "approvals").len();
        let online = self.state["online"] == true;
        let headline = if online {
            format!("{running} 运行中")
        } else {
            "连接中".into()
        };
        root = root.child(
            div()
                .flex()
                .flex_none()
                .w_full()
                .items_center()
                .gap(px(10.))
                .h(px(40.))
                .px(px(16.))
                .bg(rgb(0xffffff))
                .border_b_1()
                .border_color(rgb(RULE))
                .cursor_pointer()
                .text_sm()
                .child(div().size(px(8.)).rounded_full().bg(rgb(if online {
                    0x139e73
                } else {
                    0xdda13f
                })))
                .child(
                    div()
                        .flex_1()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(format!("Teshi  /  {}", self.project(&self.state["focus"]))),
                )
                .child(headline)
                .when(approvals > 0, |el| {
                    el.child(
                        div()
                            .text_color(rgb(0xbb3d26))
                            .child(format!("{approvals} 待审批")),
                    )
                })
                .child(div().text_color(rgb(ACCENT)).child(if self.drawer {
                    "收起"
                } else {
                    "会话"
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |view, _, _, cx| {
                        view.drawer = !view.drawer;
                        if approvals > 0 {
                            view.scroll.scroll_to_bottom();
                        }
                        cx.notify();
                    }),
                ),
        );
        if self.drawer {
            let mut drawer = div()
                .id("sessions")
                .max_h(px(218.))
                .overflow_y_scroll()
                .flex_none()
                .px(px(16.))
                .py(px(8.))
                .bg(rgb(0xffffff))
                .child(
                    button("总管 · 全部进度".into(), MINT, ACCENT).on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|view, _, _, cx| view.choose(Value::Null, cx)),
                    ),
                );
            for session in sessions {
                let id = session["id"].clone();
                let row = div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .py(px(6.))
                    .text_sm()
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .cursor_pointer()
                            .child(label(session))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |view, _, _, cx| view.choose(id.clone(), cx)),
                            ),
                    )
                    .child(div().text_color(rgb(DIM)).child(format!(
                        "{} · 排队 {}",
                        session["status"].as_str().unwrap_or(""),
                        session["queued_count"].as_u64().unwrap_or_default()
                    )));
                let backend = self.backend.clone();
                let id = session["id"].clone();
                drawer = drawer.child(row.when(active(session), |el| {
                    el.child(
                        button("停止".into(), 0xffe5df, 0xa73c31)
                            .on_mouse_down(MouseButton::Left, move |_, _, _| {
                                backend.action(json!({"op":"stop","session":id}))
                            }),
                    )
                }));
            }
            root = root.child(drawer);
        }
        root.child(self.transcript(cx)).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chat_images_are_local_ids_only() {
        let text = "消息\n![image](teshi-image://a2b3.png)\n![image](https://example.test/remote.png)\nteshi-image://../file.png";
        assert_eq!(image_ids(text).collect::<Vec<_>>(), ["a2b3.png"]);
        assert!(message_text(text).starts_with("消息\n![image](https://"));
    }
}
