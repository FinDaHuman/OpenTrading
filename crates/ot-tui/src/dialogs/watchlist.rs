//! The user's own lists of tickers, with prices from the data server.

use super::{Flow, Pane, Panel};
use crate::app::App;
use crate::ui::bar::mini;
use crate::ui::key::Key;
use crate::ui::markdown::direction;
use crate::ui::picker::{Item, Picked, Picker};
use crate::ui::text::{pad_left, truncate};
use crate::ui::theme::{self, bold, fg, mix};
use ot_core::tools::watchlist::{QuoteRow, Quotes, Watchlist, Watchlists, fetch_quotes};
use ratatui::text::{Line, Span};

pub struct WatchlistPane {
    lists: Result<Vec<Watchlist>, String>,
    picker: Picker<String>,
    open: Option<String>,
    /// None while they are on their way.
    quotes: Option<Quotes>,
}

/// "1.234.567,8", as Vietnamese boards write numbers.
fn number(v: f64) -> String {
    let text = ot_base::js::number((v.abs() * 100.0).round() / 100.0);
    let (whole, part) = text
        .split_once('.')
        .map_or((text.as_str(), None), |(w, p)| (w, Some(p)));
    let whole = ot_llm::retry::group_digits(whole.parse().unwrap_or(0.0)).replace(',', ".");
    let sign = if v < 0.0 { "-" } else { "" };
    format!(
        "{sign}{whole}{}",
        part.map(|p| format!(",{p}")).unwrap_or_default()
    )
}

fn volume(v: f64) -> String {
    let one = |v: f64| number((v * 10.0).round() / 10.0);
    match v {
        _ if v >= 1e9 => format!("{} tỷ", one(v / 1e9)),
        _ if v >= 1e6 => format!("{} tr", one(v / 1e6)),
        _ if v >= 1e3 => format!("{} N", one(v / 1e3)),
        _ => number(v),
    }
}

impl App {
    /// `/watchlist [name]` opens the panel; `new|add|rm|rename|del` change the lists. The user typed it, so
    /// nothing asks.
    pub fn watchlist_command(&mut self, args: &str) {
        let words: Vec<String> = args.split_whitespace().map(str::to_owned).collect();
        let lists = Watchlists::new(&self.rt.harness.home);
        let usage = || {
            Err("Dùng: /watchlist new <tên> · add <tên> <mã…> · rm <tên> <mã…> · rename <tên> <tên mới> · del <tên>".to_owned())
        };
        let result = match (
            words.first().map(|w| w.to_lowercase()).as_deref(),
            words.get(1..).unwrap_or_default(),
        ) {
            (Some("new"), [name, items @ ..]) => lists.create(name, items),
            (Some("add"), [name, items @ ..]) if !items.is_empty() => lists.add(name, items),
            (Some("rm"), [name, items @ ..]) if !items.is_empty() => lists.remove(name, items),
            (Some("rename"), [name, to, ..]) => lists.rename(name, to),
            (Some("del"), [name, ..]) => lists.delete(name),
            (Some("new" | "add" | "rm" | "rename" | "del"), _) => usage(),
            _ => return WatchlistPane::open(self, words.first()),
        };
        match result {
            Ok(text) => self.done(text),
            Err(error) => self.fail(error),
        }
    }
}

impl WatchlistPane {
    pub fn open(app: &mut App, name: Option<&String>) {
        let mut pane = Self {
            lists: Ok(Vec::new()),
            picker: Picker::new(Vec::new()),
            open: None,
            quotes: None,
        };
        pane.read(app);
        pane.open = name.map(|n| n.to_uppercase()).filter(|n| pane.list(n).is_some());
        let fetch = pane.open.is_some();
        app.open(pane);
        if fetch {
            Self::fetch(app);
        }
    }

    fn read(&mut self, app: &App) {
        self.lists = Watchlists::new(&app.rt.harness.home)
            .read()
            .map(|store| store.into_values().collect());
        let item = |w: &Watchlist| {
            let symbols = if w.symbols.is_empty() {
                "(trống)".into()
            } else {
                truncate(&w.symbols.join(", "), 60)
            };
            Item::new(&w.name, w.name.to_uppercase())
                .hint(format!("{} mã · {symbols}", w.symbols.len()))
                .mark("◆")
        };
        self.picker.set(self.lists.iter().flatten().map(item).collect());
    }

    fn list(&self, name: &str) -> Option<&Watchlist> {
        self.lists
            .as_ref()
            .ok()?
            .iter()
            .find(|w| w.name.to_uppercase() == name)
    }

    fn fetch(app: &mut App) {
        let Some(pane) = app.pane_as::<Self>() else {
            return;
        };
        pane.quotes = None;
        let Some((name, symbols)) = pane
            .open
            .clone()
            .and_then(|n| Some((n.clone(), pane.list(&n)?.symbols.clone())))
        else {
            return;
        };
        let (rt, ui) = (app.rt.clone(), app.ui.clone());
        tokio::spawn(async move {
            let quotes = fetch_quotes(&rt.registry, &symbols).await;
            ui.tell(move |app| {
                if let Some(pane) = app.pane_as::<Self>().filter(|p| p.open.as_ref() == Some(&name)) {
                    pane.quotes = Some(quotes);
                }
            });
        });
    }

    fn row(quote: &QuoteRow, most: f64) -> Line<'static> {
        let change = quote.change_pct;
        let color = match change {
            Some(c) if c != 0.0 => direction(c > 0.0),
            _ => theme::THAM,
        };
        let arrow = match change {
            Some(c) if c > 0.0 => "▲",
            Some(c) if c < 0.0 => "▼",
            _ => "■",
        };
        let text = change.map_or_else(String::new, |c| {
            format!("{}{}%", if c > 0.0 { "+" } else { "" }, number(c))
        });
        Line::from(vec![
            Span::styled(format!("  {arrow} "), fg(color)),
            Span::styled(crate::ui::text::pad(&quote.symbol, 8), bold(color)),
            Span::styled(
                pad_left(&quote.price.map_or_else(|| "—".into(), number), 12),
                bold(color),
            ),
            Span::styled(pad_left(&text, 10), fg(color)),
            Span::raw("   "),
            Span::styled(
                crate::ui::text::pad(&mini(quote.volume.unwrap_or(0.0), most, 12), 12),
                fg(mix(theme::BG, theme::SAN, 0.6)),
            ),
            Span::styled(
                quote
                    .volume
                    .map(|v| format!(" KL {}", volume(v)))
                    .unwrap_or_default(),
                fg(theme::TX3),
            ),
        ])
    }
}

impl Pane for WatchlistPane {
    fn key(&mut self, app: &mut App, key: &Key) -> Flow {
        if self.open.is_some() {
            match key.name.as_str() {
                "esc" => self.open = None,
                "r" if self.quotes.is_some() => {
                    self.read(app);
                    self.quotes = None;
                    app.ui.tell(Self::fetch);
                }
                _ => {}
            }
            return Flow::Stay;
        }
        if key.is("esc") {
            return Flow::Close;
        }
        if let Picked::Chosen(name) = self.picker.key(key) {
            self.open = Some(name);
            self.quotes = None;
            app.ui.tell(Self::fetch);
        }
        Flow::Stay
    }

    fn paste(&mut self, _app: &mut App, text: &str) {
        if self.open.is_none() {
            self.picker.paste(text);
        }
    }

    fn draw(&self, app: &App, (cells, rows): (usize, usize)) -> Panel {
        if let Some(list) = self.open.as_ref().and_then(|n| self.list(n)) {
            let mut panel = Panel::new(
                format!("◆ {} · {} mã", list.name, list.symbols.len()),
                "r làm mới · esc quay lại",
            );
            if list.symbols.is_empty() {
                panel.line(Line::styled(
                    format!("Trống. Thêm mã: /watchlist add {} VCB FPT", list.name),
                    fg(theme::TX3),
                ));
                return panel;
            }
            let Some(quotes) = &self.quotes else {
                panel.line(theme::shimmer(
                    "Đang lấy giá…",
                    theme::TX3,
                    theme::TANG,
                    app.now() as f64 / 1000.0,
                ));
                return panel;
            };
            if let Some(error) = &quotes.error {
                panel.text(error, cells, fg(theme::GIAM));
            }
            let most = quotes.rows.iter().filter_map(|r| r.volume).fold(0.0, f64::max);
            panel.body.extend(quotes.rows.iter().map(|r| Self::row(r, most)));
            if !quotes.missing.is_empty() {
                panel.text(
                    &format!("Không có giá: {}", quotes.missing.join(", ")),
                    cells,
                    fg(theme::TX3),
                );
            }
            if !quotes.rows.is_empty() {
                let at = quotes
                    .as_of
                    .as_ref()
                    .map(|t| format!(" · {t}"))
                    .unwrap_or_default();
                let source = quotes.source.as_deref().unwrap_or("vn_equity_quote_batch");
                panel.foot = vec![Line::styled(
                    truncate(&format!("nguồn: {source}{at}"), cells),
                    fg(theme::TX3),
                )];
            }
            return panel;
        }
        let mut panel = Panel::new(
            "Watchlist cá nhân",
            "enter xem giá · /watchlist new|add|rm|rename|del … để sửa · esc đóng",
        );
        match &self.lists {
            Err(error) => panel.text(error, cells, fg(theme::GIAM)),
            Ok(lists) if lists.is_empty() => {
                panel.text("Chưa có watchlist. Tạo bằng: /watchlist new dai-han rồi /watchlist add dai-han VCB FPT HPG", cells, fg(theme::TX3));
            }
            Ok(_) => panel.list(self.picker.draw(cells, rows.saturating_sub(2).min(12))),
        }
        panel
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_as_on_the_board() {
        assert_eq!(
            [1_234_567.891, -2.5, 0.0, 27.35].map(number),
            ["1.234.567,89", "-2,5", "0", "27,35"]
        );
        assert_eq!(
            [950.0, 12_340.0, 4_560_000.0, 1.2e9].map(volume),
            ["950", "12,3 N", "4,6 tr", "1,2 tỷ"]
        );
    }
}
