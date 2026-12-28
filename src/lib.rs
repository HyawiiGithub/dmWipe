//! dmWipe: mass DM deleter.
//!
//! Wipes a DM or group DM newest first, paced to the channel's delete bucket.
//! Filters keep what should stay, a dry run counts without deleting, and the
//! card pauses or cancels at any point.
//!


use std::cell::RefCell;
use std::collections::VecDeque;

use exports::raven::plugin::{commands_handler, menu_handler, ui_handler};
use raven::plugin::{
   commands::{self, Command, Outcome},
   discord,
   discord_write::{self, Write, WriteMethod},
   host::defer,
   log::{write, Level},
   types::Place,
   ui::{
      self, Align, Button, ButtonStyle, Choice, Component, FloatingPanel, MenuAction, MenuTarget,
      Mounted, Node, PanelHeight, PanelWidth, Progress, Space, Stack, Text, TextStyle,
   },
};
use raven_sdk::Tag;

/// Discord's ceiling for a message page and a bulk delete.
const PAGE: u32 = 100;
/// Roughly one host turn, so a delay in milliseconds becomes a tick count.
const TICK_MS: f64 = 16.0;
const MAX_BACKOFF_MS: f64 = 12_000.0;
/// Consecutive failures on one id before it is given up on.
const MAX_RETRIES: u32 = 6;

mod json {
   pub enum Json {
      Null,
      Bool(bool),
      Num(f64),
      Str(String),
      Arr(Vec<Json>),
      Obj(Vec<(String, Json)>),
   }

   impl Json {
      pub fn get(&self, key: &str) -> Option<&Self> {
         match self {
            Self::Obj(map) => map.iter().find(|(name, _)| name == key).map(|(_, value)| value),
            _ => None,
         }
      }

      pub fn text(&self, key: &str) -> Option<&str> {
         match self.get(key)? {
            Self::Str(text) => Some(text),
            _ => None,
         }
      }

      pub fn flag(&self, key: &str) -> Option<bool> {
         match self.get(key)? {
            Self::Bool(on) => Some(*on),
            _ => None,
         }
      }

      pub fn count(&self, key: &str) -> usize {
         match self.get(key) {
            Some(Self::Arr(items)) => items.len(),
            _ => 0,
         }
      }

      pub fn seconds(&self, key: &str) -> Option<f64> {
         match self.get(key)? {
            Self::Num(value) => Some(*value),
            _ => None,
         }
      }
   }

   pub fn parse(text: &str) -> Option<Json> {
      let mut parser = Parser {
         bytes: text.as_bytes(),
         at:   0,
      };
      let value = parser.value()?;
      parser.skip();
      Some(value)
   }

   struct Parser<'a> {
      bytes: &'a [u8],
      at:    usize,
   }

   impl Parser<'_> {
      fn skip(&mut self) {
         while let Some(&byte) = self.bytes.get(self.at) {
            if byte.is_ascii_whitespace() {
               self.at += 1;
            } else {
               break;
            }
         }
      }

      fn eat(&mut self, byte: u8) -> Option<()> {
         self.skip();
         if self.bytes.get(self.at) == Some(&byte) {
            self.at += 1;
            Some(())
         } else {
            None
         }
      }

      fn value(&mut self) -> Option<Json> {
         self.skip();
         match *self.bytes.get(self.at)? {
            b'{' => self.object(),
            b'[' => self.array(),
            b'"' => Some(Json::Str(self.string()?)),
            b't' => self.literal("true", Json::Bool(true)),
            b'f' => self.literal("false", Json::Bool(false)),
            b'n' => self.literal("null", Json::Null),
            _ => self.number(),
         }
      }

      fn literal(&mut self, word: &str, value: Json) -> Option<Json> {
         if self.bytes.get(self.at..self.at + word.len())? == word.as_bytes() {
            self.at += word.len();
            Some(value)
         } else {
            None
         }
      }

      fn number(&mut self) -> Option<Json> {
         let start = self.at;
         while let Some(&byte) = self.bytes.get(self.at) {
            if byte.is_ascii_digit() || matches!(byte, b'-' | b'+' | b'.' | b'e' | b'E') {
               self.at += 1;
            } else {
               break;
            }
         }
         let text = std::str::from_utf8(&self.bytes[start..self.at]).ok()?;
         text.parse().ok().map(Json::Num)
      }

      fn string(&mut self) -> Option<String> {
         self.eat(b'"')?;
         let mut out = String::new();
         loop {
            match *self.bytes.get(self.at)? {
               b'"' => {
                  self.at += 1;
                  return Some(out);
               }
               b'\\' => {
                  self.at += 1;
                  let escape = *self.bytes.get(self.at)?;
                  self.at += 1;
                  out.push(match escape {
                     b'n' => '\n',
                     b't' => '\t',
                     b'r' => '\r',
                     b'b' => '\u{8}',
                     b'f' => '\u{c}',
                     b'u' => {
                        let hex = self.bytes.get(self.at..self.at + 4)?;
                        self.at += 4;
                        let code = u32::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()?;
                        char::from_u32(code).unwrap_or('\u{fffd}')
                     }
                     other => char::from(other),
                  });
               }
               byte if byte < 0x80 => {
                  self.at += 1;
                  out.push(char::from(byte));
               }
               _ => {
                  let rest = std::str::from_utf8(&self.bytes[self.at..]).ok()?;
                  let ch = rest.chars().next()?;
                  self.at += ch.len_utf8();
                  out.push(ch);
               }
            }
         }
      }

      fn array(&mut self) -> Option<Json> {
         self.eat(b'[')?;
         let mut items = Vec::new();
         if self.eat(b']').is_some() {
            return Some(Json::Arr(items));
         }
         loop {
            items.push(self.value()?);
            if self.eat(b',').is_some() {
               continue;
            }
            self.eat(b']')?;
            return Some(Json::Arr(items));
         }
      }

      fn object(&mut self) -> Option<Json> {
         self.eat(b'{')?;
         let mut map = Vec::new();
         if self.eat(b'}').is_some() {
            return Some(Json::Obj(map));
         }
         loop {
            self.skip();
            let key = self.string()?;
            self.eat(b':')?;
            map.push((key, self.value()?));
            if self.eat(b',').is_some() {
               continue;
            }
            self.eat(b'}')?;
            return Some(Json::Obj(map));
         }
      }
   }
}

#[derive(raven_sdk::Tag)]
enum Tag {
   MenuWipe,
   MenuDryRun,
   MenuPause,
   MenuCancel,
   CardPause,
   CardCancel,
   CardClose,
   CardBar,
   CardLine,
   CardDetail,
   CommandWipe,
   CommandStats,
   Step,
}

#[derive(raven_sdk::Choice)]
enum Backup {
   #[choice(value = "off", label = "Off")]
   Off,
   #[choice(value = "clipboard", label = "Clipboard")]
   Clipboard,
}

#[derive(raven_sdk::Settings)]
struct Options {
   #[setting(
      key = "delay",
      title = "Delay between requests",
      description = "Milliseconds between requests. A floor, not a fixed speed",
      default = 250.0
   )]
   delay:            f64,
   #[setting(
      key = "dryRun",
      title = "Dry run",
      description = "Count what would go and delete nothing, from every entry point",
      default = false
   )]
   dry_run:          bool,
   #[setting(
      key = "keepPinned",
      title = "Keep pinned",
      description = "Leave pinned messages alone",
      default = true
   )]
   keep_pinned:      bool,
   #[setting(
      key = "keepLast",
      title = "Keep newest",
      description = "Leave the newest N messages. 0 keeps none",
      default = 0.0
   )]
   keep_last:        f64,
   #[setting(
      key = "keepLinks",
      title = "Keep links",
      description = "Keep messages containing a link",
      default = false
   )]
   keep_links:       bool,
   #[setting(
      key = "keepAttachments",
      title = "Keep attachments",
      description = "Keep messages with attachments",
      default = true
   )]
   keep_attachments: bool,
   #[setting(
      key = "keepReactions",
      title = "Keep reactions",
      description = "Keep messages that have reactions",
      default = false
   )]
   keep_reactions:   bool,
   #[setting(
      key = "keepBots",
      title = "Keep bots",
      description = "Keep messages sent by bots and webhooks",
      default = true
   )]
   keep_bots:        bool,
   #[setting(
      key = "keepText",
      title = "Keep matching text",
      description = "Case-insensitive substring to keep. Empty keeps nothing",
      default = ""
   )]
   keep_text:        String,
   #[setting(
      key = "backup",
      title = "Backup",
      description = "Copy the raw messages to the clipboard once the run ends",
      default = Backup::Off
   )]
   backup:           Backup,
}

struct Filters {
   pinned:      bool,
   links:       bool,
   attachments: bool,
   reactions:   bool,
   bots:        bool,
   text:        String,
   last:        u64,
}

impl Filters {
   fn from(options: &Options) -> Self {
      Self {
         pinned:      options.keep_pinned,
         links:       options.keep_links,
         attachments: options.keep_attachments,
         reactions:   options.keep_reactions,
         bots:        options.keep_bots,
         text:        options.keep_text.trim().to_lowercase(),
         last:        options.keep_last.max(0.0) as u64,
      }
   }

   fn keeps(&self, message: &json::Json) -> bool {
      if self.pinned && message.flag("pinned") == Some(true) {
         return true;
      }
      if self.attachments && message.count("attachments") > 0 {
         return true;
      }
      if self.reactions && message.count("reactions") > 0 {
         return true;
      }
      if self.bots
         && message
            .get("author")
            .and_then(|author| author.flag("bot"))
            == Some(true)
      {
         return true;
      }
      if self.links
         && message
            .text("content")
            .is_some_and(|content| content.contains("http"))
      {
         return true;
      }
      if !self.text.is_empty()
         && message
            .text("content")
            .is_some_and(|content| content.to_lowercase().contains(&self.text))
      {
         return true;
      }
      false
   }
}

#[derive(Clone, Copy, PartialEq)]
enum Phase {
   Scan,
   Delete,
}

struct Card {
   root:    Node,
   bar:     Node,
   line:    Node,
   detail:  Node,
   buttons: Node,
   pause:   Node,
   cancel:  Node,
   close:   Node,
   mounted: Option<Mounted>,
}

struct Run {
   channel:      u64,
   dry:          bool,
   phase:        Phase,
   cursor:       Option<String>,
   queue:        VecDeque<String>,
   seen:         u64,
   total:        u64,
   deleted:      u64,
   failed:       u64,
   kept:         u64,
   ticks:        u32,
   retries:      u32,
   pass:         u32,
   pass_deleted: u64,
   empty_passes: u32,
   bulk:         bool,
   paused:       bool,
   cancelled:    bool,
   scanned:      bool,
   pages:        Vec<String>,
   filters:      Filters,
   card:         Card,
}

#[derive(Default)]
struct State {
   run:     Option<Run>,
   wipe:    Option<Command>,
   stats:   Option<Command>,
   summary: Option<String>,
}

thread_local! {
   static STATE: RefCell<State> = const { RefCell::new(State {
      run:     None,
      wipe:    None,
      stats:   None,
      summary: None,
   }) };
}

fn ticks_for(ms: f64) -> u32 {
   (ms / TICK_MS).round().max(1.0) as u32
}

fn backoff(run: &mut Run, seconds: Option<f64>) {
   let ms = match seconds {
      Some(seconds) => {
         run.retries = 0;
         seconds * 1000.0
      }
      None => {
         run.retries = (run.retries + 1).min(MAX_RETRIES);
         1000.0 * 2f64.powi(run.retries as i32)
      }
   };
   run.ticks = ticks_for(ms.min(MAX_BACKOFF_MS));
}

fn line(text: String) -> Node {
   Node::create(
      Tag::CardLine.into(),
      &Component::Text(Text {
         value: text,
         style: TextStyle::Body,
         color: None,
      }),
   )
   .expect("text")
}

fn detail(text: String) -> Node {
   Node::create(
      Tag::CardDetail.into(),
      &Component::Text(Text {
         value: text,
         style: TextStyle::Muted,
         color: None,
      }),
   )
   .expect("text")
}

fn button(tag: Tag, label: &str, style: ButtonStyle) -> Node {
   Node::create(
      tag.into(),
      &Component::Button(Button {
         label:    label.to_owned(),
         icon:     None,
         style,
         active:   false,
         disabled: false,
      }),
   )
   .expect("button")
}

fn build_card() -> Option<Card> {
   let root = Node::create(
      0,
      &Component::Column(Stack {
         gap:   Space::Sm,
         align: Align::Start,
         wrap:  false,
      }),
   )
   .ok()?;
   let bar = Node::create_progress(
      Tag::CardBar.into(),
      &Progress {
         value: 0.0,
         label: "Progress".to_owned(),
      },
   )
   .ok()?;
   let line = line("0 / 0 deleted".to_owned());
   let detail = detail("scanning".to_owned());
   let buttons = Node::create(
      0,
      &Component::Row(Stack {
         gap:   Space::Sm,
         align: Align::Center,
         wrap:  false,
      }),
   )
   .ok()?;
   let pause = button(Tag::CardPause, "Pause", ButtonStyle::Secondary);
   let cancel = button(Tag::CardCancel, "Cancel", ButtonStyle::Danger);
   let close = button(Tag::CardClose, "Close", ButtonStyle::Ghost);

   root.insert(&bar, None);
   root.insert(&line, None);
   root.insert(&detail, None);
   root.insert(&buttons, None);
   buttons.insert(&pause, None);
   buttons.insert(&cancel, None);

   Some(Card {
      root,
      bar,
      line,
      detail,
      buttons,
      pause,
      cancel,
      close,
      mounted: None,
   })
}

fn mount(card: &mut Card) {
   let header = detail("newest first · Discord paced".to_owned());
   let panel = FloatingPanel {
      at:            None,
      minimized:     false,
      drag_anywhere: true,
      minimizable:   true,
      closable:      false,
      max_height:    PanelHeight::Fit,
      width:         PanelWidth::Standard,
      min_width:     None,
      max_width:     None,
   };
   match ui::open_floating_panel("dmWipe", &panel, &card.root, Some(&header)) {
      Ok(mounted) => card.mounted = Some(mounted),
      Err(err) => write(
         Level::Warn,
         &format!("dmWipe: no card: {}", err.name()),
      ),
   }
}

fn refresh(run: &Run) {
   let value = if run.total == 0 {
      0.0
   } else {
      (run.deleted as f32 / run.total as f32).clamp(0.0, 1.0)
   };
   let _ = run.bar.update_progress(&Progress {
      value,
      label: format!("{} of {} deleted", run.deleted, run.total),
   });
   let _ = run.line.update(&Component::Text(Text {
      value: format!(
         "{} / {} deleted  ({} kept, {} failed)",
         run.deleted, run.total, run.kept, run.failed
      ),
      style: TextStyle::Body,
      color: None,
   }));
   let mode = if run.dry { "dry run" } else { "delete" };
   let state = if run.cancelled {
      "stopping"
   } else if run.paused {
      "paused"
   } else {
      "running"
   };
   let _ = run.detail.update(&Component::Text(Text {
      value: format!("pass {} · {mode} · {state}", run.pass),
      style: TextStyle::Muted,
      color: None,
   }));
}

fn refresh_state() {
   STATE.with_borrow(|state| {
      if let Some(run) = &state.run {
         refresh(run);
      }
   });
}

fn settle() {
   let drained = STATE.with_borrow(|state| {
      state
         .run
         .as_ref()
         .is_some_and(|run| run.queue.is_empty() && run.scanned)
   });
   if drained {
      end_pass();
   } else {
      refresh_state();
   }
}

async fn start(channel: u64, dry: bool) {
   let busy = STATE.with_borrow(|state| state.run.is_some());
   if busy {
      ui::toast("A wipe is already running");
      return;
   }
   let options = Options::load();
   let dry = dry || options.dry_run;
   let filters = Filters::from(&options);
   let ticks = ticks_for(options.delay.max(0.0));
   let Some(mut card) = build_card() else {
      ui::toast("Couldn't open the wipe card");
      return;
   };
   mount(&mut card);
   STATE.with_borrow_mut(|state| {
      state.run = Some(Run {
         channel,
         dry,
         phase: Phase::Scan,
         cursor: None,
         queue: VecDeque::new(),
         seen: 0,
         total: 0,
         deleted: 0,
         failed: 0,
         kept: 0,
         ticks,
         retries: 0,
         pass: 1,
         pass_deleted: 0,
         empty_passes: 0,
         bulk: true,
         paused: false,
         cancelled: false,
         scanned: false,
         pages: Vec::new(),
         filters,
         card,
      });
   });
   refresh_state();
   defer(Tag::Step.into(), 0);
}

fn finish(reason: &str) {
   let done = STATE.with_borrow_mut(|state| state.run.take());
   let Some(run) = done else { return };

   let summary = format!(
      "{reason}\n{} deleted, {} failed, {} kept",
      run.deleted, run.failed, run.kept
   );
   let _ = run.bar.update_progress(&Progress {
      value: if run.total == 0 {
         1.0
      } else {
         (run.deleted as f32 / run.total as f32).clamp(0.0, 1.0)
      },
      label: "Finished".to_owned(),
   });
   let _ = run.line.update(&Component::Text(Text {
      value: format!(
         "{} deleted · {} failed · {} kept",
         run.deleted, run.failed, run.kept
      ),
      style: TextStyle::Heading,
      color: None,
   }));
   let _ = run.detail.update(&Component::Text(Text {
      value: reason.to_owned(),
      style: TextStyle::Muted,
      color: None,
   }));

   let _ = run.card.pause.update(&Component::Button(Button {
      label:    "Pause".to_owned(),
      icon:     None,
      style:    ButtonStyle::Secondary,
      active:   false,
      disabled: true,
   }));
   let _ = run.card.cancel.update(&Component::Button(Button {
      label:    "Cancel".to_owned(),
      icon:     None,
      style:    ButtonStyle::Danger,
      active:   false,
      disabled: true,
   }));
   let _ = run.card.buttons.insert(&run.card.close, None);

   if matches!(Options::load().backup, Backup::Clipboard) && !run.pages.is_empty() {
      let joined = run.pages.join(",").replace("],[", ",");
      let inner = joined
         .trim()
         .trim_start_matches('[')
         .trim_end_matches(']')
         .to_owned();
      ui::copy(&format!("[{inner}]"));
   }

   ui::notify("dmWipe", Some(&summary), false);
   ui::toast(&format!("dmWipe: {reason}"));
   STATE.with_borrow_mut(|state| state.summary = Some(summary));
}

async fn scan() {
   let (channel, cursor) = STATE.with_borrow(|state| {
      state
         .run
         .as_ref()
         .map(|run| (run.channel, run.cursor.clone()))
   })
   .unwrap_or((0, None));

   let mut path = format!("/channels/{channel}/messages?limit={PAGE}");
   if let Some(before) = &cursor {
      path.push_str("&before=");
      path.push_str(before);
   }

   let response = discord::get(&path).await;
   match response {
      Ok(response) if response.status == 200 => apply_page(&response.body),
      Ok(response) if response.status == 429 => {
         let wait = json::parse(&response.body).and_then(|body| body.seconds("retry_after"));
         STATE.with_borrow_mut(|state| {
            if let Some(run) = state.run.as_mut() {
               backoff(run, wait);
            }
         });
      }
      Ok(response) if matches!(response.status, 401 | 403 | 404) => {
         finish("cannot read this channel");
      }
      Ok(_) => STATE.with_borrow_mut(|state| {
         if let Some(run) = state.run.as_mut() {
            backoff(run, None);
         }
      }),
      Err(err) => {
         write(Level::Warn, &format!("dmWipe: {}", err.name()));
         STATE.with_borrow_mut(|state| {
            if let Some(run) = state.run.as_mut() {
               backoff(run, None);
            }
         });
      }
   }
}

fn apply_page(body: &str) {
   let Some(json::Json::Arr(items)) = json::parse(body) else {
      finish("unreadable page");
      return;
   };

   let short = items.len() < PAGE as usize;
   let oldest = items
      .iter()
      .filter_map(|item| item.text("id"))
      .next_back()
      .map(str::to_owned);

   STATE.with_borrow_mut(|state| {
      let Some(run) = state.run.as_mut() else { return };
      for item in &items {
         run.seen += 1;
         let keep = run.seen <= run.filters.last || run.filters.keeps(item);
         if keep {
            run.kept += 1;
            continue;
         }
         if let Some(id) = item.text("id") {
            run.total += 1;
            run.queue.push_back(id.to_owned());
         }
      }
      if !run.dry && !run.queue.is_empty() {
         run.phase = Phase::Delete;
      }
      run.cursor = oldest;
      if short {
         run.scanned = true;
      }
      if !body.is_empty() {
         run.pages.push(body.trim().to_owned());
      }
   });

   let (drained, dry_done) = STATE.with_borrow(|state| {
      state
         .run
         .as_ref()
         .map(|run| (run.queue.is_empty() && run.scanned, run.dry && run.scanned))
         .unwrap_or((false, false))
   });
   refresh_state();
   if dry_done {
      finish("all messages gone");
   } else if drained {
      end_pass();
   }
}

fn end_pass() {
   let mut finished = false;
   STATE.with_borrow_mut(|state| {
      let Some(run) = state.run.as_mut() else { return };
      if run.pass_deleted == 0 {
         run.empty_passes += 1;
      } else {
         run.empty_passes = 0;
      }
      if run.total == 0 || run.empty_passes >= 2 {
         finished = true;
      } else {
         run.pass += 1;
         run.pass_deleted = 0;
         run.scanned = false;
         run.cursor = None;
         run.phase = Phase::Scan;
      }
   });
   if finished {
      finish("all messages gone");
   } else {
      refresh_state();
   }
}

async fn delete() {
   let (channel, ids, pass, bulk) = STATE.with_borrow(|state| {
      state.run.as_ref().map_or((0, Vec::new(), 0, false), |run| {
         (
            run.channel,
            run.queue
               .iter()
               .take(PAGE as usize)
               .cloned()
               .collect::<Vec<_>>(),
            run.pass,
            run.bulk,
         )
      })
   });
   if ids.is_empty() {
      end_pass();
      return;
   }

   if bulk && pass == 1 && ids.len() >= 2 {
      let list = ids
         .iter()
         .map(|id| format!("\"{id}\""))
         .collect::<Vec<_>>()
         .join(",");
      let response = discord_write::send(&Write {
         method: WriteMethod::Post,
         path:   format!("/channels/{channel}/messages/bulk-delete"),
         body:   Some(format!("{{\"messages\":[{list}]}}")),
      })
      .await;

      match response {
         Ok(response) if matches!(response.status, 200 | 204) => {
            let count = ids.len() as u64;
            STATE.with_borrow_mut(|state| {
               if let Some(run) = state.run.as_mut() {
                  run.queue.drain(..ids.len());
                  run.deleted += count;
                  run.pass_deleted += count;
                  run.retries = 0;
                  run.ticks = ticks_for(Options::load().delay.max(0.0));
               }
            });
            settle();
            return;
         }
         Ok(response) if matches!(response.status, 400 | 403 | 404) => {
            STATE.with_borrow_mut(|state| {
               if let Some(run) = state.run.as_mut() {
                  run.bulk = false;
                  run.ticks = ticks_for(Options::load().delay.max(0.0));
               }
            });
            settle();
            return;
         }
         Ok(response) if response.status == 429 => {
            let wait = json::parse(&response.body).and_then(|body| body.seconds("retry_after"));
            STATE.with_borrow_mut(|state| {
               if let Some(run) = state.run.as_mut() {
                  backoff(run, wait);
               }
            });
            settle();
            return;
         }
         _ => {}
      }
   }

   let id = &ids[0];
   let response = discord_write::send(&Write {
      method: WriteMethod::Delete,
      path:   format!("/channels/{channel}/messages/{id}"),
      body:   None,
   })
   .await;

   match response {
      Ok(response) => match response.status {
         200 | 204 | 404 => {
            STATE.with_borrow_mut(|state| {
               if let Some(run) = state.run.as_mut() {
                  run.queue.pop_front();
                  run.deleted += 1;
                  run.pass_deleted += 1;
                  run.retries = 0;
                  run.ticks = ticks_for(Options::load().delay.max(0.0));
               }
            });
         }
         429 => {
            let wait = json::parse(&response.body).and_then(|body| body.seconds("retry_after"));
            STATE.with_borrow_mut(|state| {
               if let Some(run) = state.run.as_mut() {
                  backoff(run, wait);
               }
            });
         }
         401 | 403 => {
            STATE.with_borrow_mut(|state| {
               if let Some(run) = state.run.as_mut() {
                  run.queue.pop_front();
                  run.failed += 1;
                  run.retries = 0;
                  run.ticks = ticks_for(Options::load().delay.max(0.0));
               }
            });
         }
         _ => {
            STATE.with_borrow_mut(|state| {
               if let Some(run) = state.run.as_mut() {
                  if run.retries >= MAX_RETRIES {
                     run.queue.pop_front();
                     run.failed += 1;
                     run.retries = 0;
                  } else {
                     backoff(run, None);
                  }
               }
            });
         }
      },
      Err(err) => {
         write(Level::Warn, &format!("dmWipe: {}", err.name()));
         STATE.with_borrow_mut(|state| {
            if let Some(run) = state.run.as_mut() {
               backoff(run, None);
            }
         });
      }
   }

   settle();
}

async fn step() {
   enum Plan {
      Finish,
      Wait,
      Scan,
      Delete,
   }

   let plan = STATE.with_borrow_mut(|state| {
      let Some(run) = state.run.as_mut() else {
         return None;
      };
      if run.cancelled {
         return Some(Plan::Finish);
      }
      if run.paused {
         return Some(Plan::Wait);
      }
      if run.ticks > 0 {
         run.ticks -= 1;
         return Some(Plan::Wait);
      }
      Some(match run.phase {
         Phase::Scan => Plan::Scan,
         Phase::Delete => Plan::Delete,
      })
   });

   match plan {
      None => {}
      Some(Plan::Finish) => {
         finish("stopped");
         return;
      }
      Some(Plan::Wait) => {}
      Some(Plan::Scan) => scan().await,
      Some(Plan::Delete) => delete().await,
   }

   let alive = STATE.with_borrow(|state| state.run.is_some());
   if alive {
      defer(Tag::Step.into(), 0);
   }
}

fn toggle_pause() {
   let paused = STATE.with_borrow_mut(|state| {
      state.run.as_mut().map(|run| {
         run.paused = !run.paused;
         run.paused
      })
   });
   let Some(paused) = paused else {
      ui::toast("Nothing is running");
      return;
   };
   STATE.with_borrow(|state| {
      if let Some(run) = &state.run {
         let _ = run.pause.update(&Component::Button(Button {
            label:    if paused { "Resume" } else { "Pause" }.to_owned(),
            icon:     None,
            style:    ButtonStyle::Secondary,
            active:   paused,
            disabled: false,
         }));
      }
   });
   refresh_state();
}

fn cancel() {
   let running = STATE.with_borrow_mut(|state| {
      state.run.as_mut().map(|run| {
         run.cancelled = true;
         run.ticks = 0;
      })
   });
   if running.is_none() {
      ui::toast("Nothing is running");
   }
}

fn rows() {
   let wipe = MenuAction {
      row:         Choice {
         label:  "Delete all messages".to_owned(),
         icon:   None,
         danger: true,
      },
      priority:    10,
      conditional: true,
      children:    Vec::new(),
   };
   let dry = MenuAction {
      row:         Choice {
         label:  "Dry run (preview)".to_owned(),
         icon:   None,
         danger: false,
      },
      priority:    9,
      conditional: true,
      children:    Vec::new(),
   };
   let _ = ui::add_menu_action(Tag::MenuWipe.into(), MenuTarget::Channel, wipe);
   let _ = ui::add_menu_action(Tag::MenuDryRun.into(), MenuTarget::Channel, dry);
}

fn last_summary() -> String {
   STATE.with_borrow(|state| {
      state
         .summary
         .clone()
         .unwrap_or_else(|| "No run yet".to_owned())
   })
}

struct DmWipe;

#[raven_sdk::plugin(
   platform: "desktop",
   grants: [discord_write],
   settings: Options,
   description: "Deletes every message in a DM or group DM, with a live progress card, filters and a dry run",
   version: "1.2.0",
   author: "Hyawii",
)]
impl Plugin for DmWipe {
   async fn init() -> Result<(), String> {
      let wipe = commands::register(
         Tag::CommandWipe.into(),
         "wipe",
         "Delete every message in this DM. Run again while active to stop",
         None,
      )?;
      let stats = commands::register(
         Tag::CommandStats.into(),
         "wipestats",
         "Show the last wipe summary",
         None,
      )?;
      STATE.with_borrow_mut(|state| {
         state.wipe = Some(wipe);
         state.stats = Some(stats);
      });
      rows();
      Ok(())
   }

   async fn deferred(tag: Tag, _id: u64) {
      if matches!(tag, Tag::Step) {
         step().await;
      }
   }

   async fn ui_event(tag: Tag, event: ui_handler::Event, _place: Place) {
      if !matches!(event, ui_handler::Event::Press) {
         return;
      }
      match tag {
         Tag::CardPause | Tag::MenuPause => toggle_pause(),
         Tag::CardCancel | Tag::MenuCancel => cancel(),
         Tag::CardClose => {
            STATE.with_borrow_mut(|state| {
               if let Some(mut run) = state.run.take() {
                  run.card.mounted = None;
               }
            });
         }
         _ => {}
      }
   }

   fn menu_action_visible(tag: Tag, target: MenuTarget, _id: u64) -> bool {
      matches!(
         tag,
         Tag::MenuWipe | Tag::MenuDryRun | Tag::MenuPause | Tag::MenuCancel
      ) && target == MenuTarget::Channel
   }

   async fn menu_action(tag: Tag, _child: Option<u32>, _target: MenuTarget, id: u64) {
      match tag {
         Tag::MenuWipe => start(id, false).await,
         Tag::MenuDryRun => start(id, true).await,
         Tag::MenuPause => toggle_pause(),
         Tag::MenuCancel => cancel(),
         _ => {}
      }
   }

   async fn command(tag: Tag, args: String, place: Place) -> Outcome {
      match tag {
         Tag::CommandWipe => {
            if STATE.with_borrow(|state| state.run.is_some()) {
               cancel();
               return Outcome::Reply("Stopping".to_owned());
            }
            let Some(channel) = place.channel else {
               return Outcome::Reply("Open a DM first".to_owned());
            };
            let dry = args.trim().eq_ignore_ascii_case("dry");
            start(channel, dry).await;
            Outcome::Reply(if dry {
               "Dry run started".to_owned()
            } else {
               "Wipe started".to_owned()
            })
         }
         Tag::CommandStats => Outcome::Reply(last_summary()),
         _ => Outcome::None,
      }
   }
}
