use super::{Ui, widgets::*};
use crate::palette::{Palette, Rgb, SYSTEM, system_sample};
use adw::prelude::*;
use anyhow::{Context, Result};
use gtk::{Align, cairo, gio};
use std::rc::Rc;

fn css(p: &Palette) -> String {
    // Rewaita and other user stylesheets set inherited defaults on :root.
    // Set our semantic colors on the window's content instead of competing
    // on :root or raising our provider above GTK's user stylesheet.
    format!(
        r#"
    .writer-local-palette > * {{
        --window-bg-color: {panel}; --window-fg-color: {ink};
        --view-bg-color: {canvas}; --view-fg-color: {ink};
        --headerbar-bg-color: {panel}; --headerbar-fg-color: {ink};
        --headerbar-backdrop-color: {panel}; --headerbar-border-color: {border};
        --sidebar-bg-color: {panel}; --sidebar-fg-color: {ink};
        --sidebar-backdrop-color: {panel}; --sidebar-border-color: {border};
        --active-toggle-bg-color: alpha({ink}, .12); --active-toggle-fg-color: {ink};
        --card-bg-color: {card}; --card-fg-color: {ink};
        --popover-bg-color: {card}; --popover-fg-color: {ink};
        --dialog-bg-color: {panel}; --dialog-fg-color: {ink};
        --accent-bg-color: {accent}; --accent-fg-color: {accent_ink}; --accent-color: {accent};
    }}
    .writer-local-palette {{ background-color: {panel}; color: {ink}; }}
    .writer-local-palette .dim-label {{ color: {muted}; opacity: 1; }}
    .writer-local-palette .inspector textview, .writer-local-palette .inspector textview text,
    .writer-local-palette .source-editor, .writer-local-palette .source-editor text {{ background: {canvas}; color: {ink}; }}
    .writer-local-palette textview text selection {{ background: {accent}; color: {accent_ink}; }}
    "#,
        panel = p.panel,
        canvas = p.canvas,
        ink = p.ink,
        border = p.border,
        card = p.canvas.blend(p.ink, if p.dark { 0.10 } else { 0.02 }),
        accent = p.accent,
        accent_ink = p.accent_ink,
        muted = p.muted
    )
}

fn color(ctx: &cairo::Context, rgb: Rgb) {
    let (r, g, b) = rgb.components();
    ctx.set_source_rgb(r, g, b);
}
fn rect(ctx: &cairo::Context, x: f64, y: f64, w: f64, h: f64, rgb: Rgb) {
    color(ctx, rgb);
    ctx.rectangle(x, y, w.max(0.0), h.max(0.0));
    let _ = ctx.fill();
}
fn paint_swatch(ctx: &cairo::Context, x: f64, width: f64, height: f64, p: &Palette) {
    rect(ctx, x, 0.0, width, height, p.canvas);
    rect(ctx, x, 0.0, width, 7.0, p.panel);
    rect(ctx, x, height - 9.0, width, 9.0, p.panel);
    color(ctx, p.ink);
    ctx.select_font_face("serif", cairo::FontSlant::Normal, cairo::FontWeight::Normal);
    ctx.set_font_size(26.0);
    ctx.move_to(x + 10.0, 38.0);
    let _ = ctx.show_text("Aa");
    let chip = ((width - 27.0) / 3.0).min(42.0);
    for (i, tone) in [p.accent, p.before, p.after].into_iter().enumerate() {
        rect(
            ctx,
            x + 10.0 + (chip + 3.0) * i as f64,
            height - 24.0,
            chip,
            9.0,
            tone,
        );
    }
}
fn swatch(palette: Option<Palette>) -> gtk::DrawingArea {
    let art = gtk::DrawingArea::builder()
        .content_width(174)
        .content_height(66)
        .hexpand(true)
        .build();
    art.add_css_class("palette-sample");
    art.set_draw_func(move |_, ctx, w, h| {
        let (w, h, r) = (f64::from(w), f64::from(h), 8.0);
        let pi = std::f64::consts::PI;
        ctx.new_sub_path();
        ctx.arc(w - r, r, r, -pi / 2.0, 0.0);
        ctx.arc(w - r, h - r, r, 0.0, pi / 2.0);
        ctx.arc(r, h - r, r, pi / 2.0, pi);
        ctx.arc(r, r, r, pi, 3.0 * pi / 2.0);
        ctx.close_path();
        ctx.clip();
        if let Some(p) = &palette {
            paint_swatch(ctx, 0.0, w, h, p);
        } else {
            paint_swatch(ctx, 0.0, w / 2.0, h, &system_sample(false));
            paint_swatch(ctx, w / 2.0, w / 2.0, h, &system_sample(true));
        }
    });
    art
}

impl Ui {
    pub(super) fn set_theme(&self, active: Option<Palette>) {
        let material = active.as_ref().map(css).unwrap_or_default();
        self.theme_css.load_from_string(&material);
        if active.is_some() {
            self.window.add_css_class("writer-local-palette");
        } else {
            self.window.remove_css_class("writer-local-palette");
        }
        let scheme = match &active {
            Some(p) if p.dark => adw::ColorScheme::ForceDark,
            Some(_) => adw::ColorScheme::ForceLight,
            None => adw::ColorScheme::Default,
        };
        *self.theme.borrow_mut() = active;
        adw::StyleManager::default().set_color_scheme(scheme);
        self.paint_diff();
    }
    fn save_theme(&self, id: &str) -> Result<()> {
        self.store.choose(id)?;
        self.set_theme(self.store.current());
        Ok(())
    }

    fn chips(self: &Rc<Self>, grid: &gtk::FlowBox) {
        grid.remove_all();
        let chosen = self
            .theme
            .borrow()
            .as_ref()
            .map_or(SYSTEM.to_string(), |p| p.id.clone());
        let mut group: Option<gtk::ToggleButton> = None;
        let colors = self.store.catalog();
        for palette in std::iter::once(None).chain(colors.into_iter().map(Some)) {
            let card = gtk::ToggleButton::new();
            card.add_css_class("palette-option");
            card.set_size_request(192, -1);
            if let Some(group) = &group {
                card.set_group(Some(group));
            } else {
                group = Some(card.clone());
            }
            let contents = gtk::Box::new(V, 9);
            contents.append(&swatch(palette.clone()));
            let row = gtk::Box::new(H, 5);
            let (id, name) = palette.as_ref().map_or((SYSTEM, "跟随系统"), |p| {
                (p.id.as_str(), p.name.as_str())
            });
            let title = label(name, &["heading"], false);
            fit_label(&title);
            title.set_hexpand(true);
            row.append(&title);
            let check = gtk::Image::from_icon_name("object-select-symbolic");
            check.add_css_class("palette-check");
            row.append(&check);
            contents.append(&row);
            let detail = palette.as_ref().map_or("沿用系统主题", |p| {
                if p.dark { "深色" } else { "浅色" }
            });
            contents.append(&label(detail, &["caption", "dim-label"], false));
            card.set_child(Some(&contents));
            card.set_tooltip_text(Some(name));
            card.set_active(id == chosen);
            let id = id.to_owned();
            let weak = Rc::downgrade(self);
            let weak_grid = grid.downgrade();
            card.connect_toggled(move |button| {
                if button.is_active()
                    && let Some(ui) = weak.upgrade()
                    && let Err(err) = ui.save_theme(&id)
                {
                    message(&ui.window, &err);
                    if let Some(grid) = weak_grid.upgrade() {
                        ui.chips(&grid);
                    }
                }
            });
            grid.append(&card);
        }
    }

    pub(super) fn palettes(self: &Rc<Self>) {
        let dialog = adw::Dialog::builder()
            .content_width(688)
            .content_height(592)
            .build();
        let toolbar = adw::ToolbarView::new();
        let header = adw::HeaderBar::new();
        header.set_title_widget(Some(&adw::WindowTitle::new("配色方案", "外观")));
        let close = primary("完成");
        let weak_dialog = dialog.downgrade();
        close.connect_clicked(move |_| {
            if let Some(dialog) = weak_dialog.upgrade() {
                dialog.close();
            }
        });
        header.pack_end(&close);
        toolbar.add_top_bar(&header);
        let content = gtk::Box::new(V, 15);
        margins(&content, 20, 22, 22);
        content.append(&label("为工作台选择一套颜色", &["title-2"], true));
        content.append(&label(
            "内置或导入的配色只用于 Writer Copilot。想沿用 Rewaita 等 GTK 主题，请选「跟随系统」。",
            &["dim-label"],
            true,
        ));
        let grid = gtk::FlowBox::builder()
            .column_spacing(10)
            .row_spacing(10)
            .homogeneous(true)
            .min_children_per_line(1)
            .max_children_per_line(3)
            .selection_mode(gtk::SelectionMode::None)
            .build();
        self.chips(&grid);
        content.append(&grid);
        let footer = gtk::Box::new(H, 8);
        footer.set_halign(Align::Start);
        let import = gtk::Button::with_label("导入 Ptyxis .palette…");
        import.set_tooltip_text(Some(
            "读取 Foreground、Background 和相关 ANSI 色，生成工作台配色。",
        ));
        footer.append(&import);
        content.append(&footer);
        let parent = gtk::Box::new(V, 0);
        parent.append(&content);
        toolbar.set_content(Some(&scroll(&parent, false)));
        dialog.set_child(Some(&toolbar));
        let weak = Rc::downgrade(self);
        let weak_grid = grid.downgrade();
        import.connect_clicked(move |_| {
            if let Some(ui) = weak.upgrade()
                && let Some(grid) = weak_grid.upgrade()
            {
                ui.import_palette(&grid);
            }
        });
        dialog.present(Some(&self.window));
    }

    fn import_palette(self: &Rc<Self>, grid: &gtk::FlowBox) {
        let filter = gtk::FileFilter::new();
        filter.set_name(Some("Ptyxis 调色板"));
        filter.add_suffix("palette");
        let filters = gio::ListStore::new::<gtk::FileFilter>();
        filters.append(&filter);
        let chooser = gtk::FileDialog::builder()
            .title("导入 Ptyxis 调色板")
            .filters(&filters)
            .build();
        let weak = Rc::downgrade(self);
        let grid = grid.downgrade();
        chooser.open(Some(&self.window), gio::Cancellable::NONE, move |file| {
            let Some(ui) = weak.upgrade() else {
                return;
            };
            match file {
                Ok(file) => ui.result((|| {
                    let path = file.path().context("请选择本地 .palette 文件。")?;
                    let added = ui.store.import(&path)?;
                    let first = added.first().context("文件中没有调色板。")?;
                    ui.save_theme(&first.id)?;
                    if let Some(grid) = grid.upgrade() {
                        ui.chips(&grid);
                    }
                    ui.notice(&format!("已导入配色：{}", first.name));
                    Ok(())
                })()),
                Err(err)
                    if err.matches(gtk::DialogError::Dismissed)
                        || err.matches(gtk::DialogError::Cancelled) => {}
                Err(err) => message(&ui.window, &err.into()),
            }
        });
    }
}
