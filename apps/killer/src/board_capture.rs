//! Replay Community Board HTML captured at the server's ShowBoard boundary.
//! KILLER_CLIENT_DIR and BOARD_PAGES point to an Interlude install and a directory
//! of final HTML files. PNGs are written alongside the inputs.
use crate::ui2d::tests::game_ui;
use killer_assets::client::Client;
use killer_assets::textures::{BankSource, TextureBank, write_png};
use killer_render::{camera::Camera, environment::Environment, headless::Headless};
use killer_ui::board::{BoardHit, content_rect};
use killer_ui::color::Argb;
use killer_ui::draw::DrawList;
use killer_ui::font::{BitmapFont, Glyphs};
use killer_ui::html::WidgetKind;
use killer_ui::window::{Rect, WindowId};
use std::path::PathBuf;

#[test]
#[ignore = "needs BOARD_PAGES (Community Board pages from the server), the Interlude client and a GPU"]
fn community_board_pages() {
    let dir = PathBuf::from(std::env::var_os("BOARD_PAGES").expect("BOARD_PAGES"));
    let root = PathBuf::from(std::env::var_os("KILLER_CLIENT_DIR").expect("KILLER_CLIENT_DIR"));
    let mut client = Client::open(&root).unwrap();
    let tables = client.tables().unwrap();
    let mut ui = game_ui((1024, 768));
    ui.small = BitmapFont::new(
        "L2Font-e.SmallFont-e".into(),
        Glyphs::parse(&client.read_system_file("SmallFont-e.gly").unwrap()).unwrap(),
    );
    ui.set_tab_names(&tables);
    ui.html_tables = Some(tables.into());
    let links = vec![String::new(); 8];
    let mut headless = Headless::new(686, 570).unwrap();
    let mobile = crate::mobile::Layout::browser((1688, 780), 2., [47., 0., 47., 21.]);
    let mut phone = Headless::new(1688, 780).unwrap();
    let camera =
        Camera { eye: glam::vec3(0., -300., 0.), target: glam::Vec3::ZERO, fov_x_deg: 60., near: 1., far: 5000. };
    let area = content_rect();
    let mut pages = Vec::new();
    for file in std::fs::read_dir(dir).unwrap() {
        let path = file.unwrap().path();
        if path.extension().is_some_and(|ext| ext == "html") {
            pages.push(path);
        }
    }
    assert!(!pages.is_empty());
    pages.sort();
    let mut problems = Vec::new();
    let mut bank = TextureBank::new();
    for path in pages {
        let name = path.file_stem().unwrap().to_string_lossy();
        let html: Vec<_> = std::fs::read_to_string(&path).unwrap().encode_utf16().collect();
        assert!(html.len() < 12270, "{name} exceeds three packets");
        let mut chunks = html.chunks(4090);
        for id in 101..=103 {
            let part = String::from_utf16(chunks.next().unwrap_or_default()).unwrap();
            ui.show_board(Some((&links, &format!("{id}\u{8}{part}"))));
        }
        let scale = mobile.scale(Some(&ui), None);
        let logical = ((1688. / scale).round() as i32, (780. / scale).round() as i32);
        ui.resized(logical);
        mobile.arrange(&mut ui, scale, false);
        let window = ui.desktop.window(WindowId::BOARD).unwrap().rect;
        assert!(window.x >= 0 && window.y >= 0 && window.x + window.w <= logical.0 && window.y + window.h <= logical.1);
        let board = &ui.board;
        let mut occupied = Vec::new();
        println!("{name}: height {} scroll {} chars {}", board.height, board.max_scroll(), html.len());
        if board.max_scroll() != 0 {
            problems.push(format!("{name}: scroll {}", board.max_scroll()));
        }
        for line in &board.lines {
            for fill in &line.fills {
                if fill.x < 0 || fill.y < 0 || fill.x + fill.w > area.w || fill.y + fill.h > area.h {
                    problems.push(format!("{name}: background {fill:?}"));
                }
            }
            for span in &line.spans {
                let width = ui.small.measure(span.text.trim_end()) as i32;
                let height = ui.small.line_height as i32;
                if span.x < 0 || span.x + width > area.w || line.y < 0 || line.y + height > area.h {
                    problems.push(format!("{name}: text {span:?}"));
                }
                if let Some(action) = &span.action {
                    let hit = board.hit(area.x + span.x + width / 2, area.y + line.y + height / 2, &ui.small);
                    if hit != Some(BoardHit::Link(action.clone())) {
                        problems.push(format!("{name}: link {}", span.text));
                    }
                }
                if width > 0 {
                    occupied.push((Rect::new(span.x, line.y, width, height), span.text.clone()));
                }
            }
            for widget in &line.widgets {
                let x = area.x + widget.x + widget.width / 2;
                let y = area.y + line.y + widget.height / 2;
                if widget.x < 0 || line.y < 0 || widget.x + widget.width > area.w || line.y + widget.height > area.h {
                    problems.push(format!("{name}: widget {:?} at {x},{y}", widget.kind));
                }
                let hit = board.hit(x, y, &ui.small);
                if !matches!(&widget.kind, WidgetKind::Link)
                    && !matches!(&widget.kind, WidgetKind::Image(src) if src == "L2UI.SquareBlank")
                {
                    occupied
                        .push((Rect::new(widget.x, line.y, widget.width, widget.height), format!("{:?}", widget.kind)));
                }
                match &widget.kind {
                    WidgetKind::Button { value, .. } => {
                        if ui.small.measure(value) as i32 > widget.width
                            || hit != widget.action.clone().map(BoardHit::Link)
                        {
                            problems.push(format!("{name}: button {value} at {x},{y}"));
                        }
                    }
                    WidgetKind::Edit { var, .. } if hit != Some(BoardHit::Edit(var.clone())) => {
                        problems.push(format!("{name}: edit {var} at {x},{y}"));
                    }
                    _ => {}
                }
            }
        }
        for (i, (a, label)) in occupied.iter().enumerate() {
            for (b, other) in &occupied[..i] {
                if a.x < b.x + b.w && a.x + a.w > b.x && a.y < b.y + b.h && a.y + a.h > b.y {
                    problems.push(format!("{name}: {label} {a:?} overlaps {other} {b:?}"));
                }
            }
        }
        let mut draw = DrawList::default();
        draw.draw_fill(0, 0, 686, 570, Argb(0xff6b5541));
        board.paint(&mut draw, 20, 20, false, &ui.small, 1.);
        headless.renderer_mut().set_ui(&draw, &mut BankSource { bank: &mut bank, catalog: client.catalog() });
        let rgba = headless.render(&camera, &Environment::default()).unwrap();
        write_png(&path.with_extension("png"), 686, 570, &rgba).unwrap();
        let mut draw = DrawList::default();
        draw.draw_fill(0, 0, logical.0, logical.1, Argb(0xff6b5541));
        board.paint(&mut draw, window.x, window.y, false, &ui.small, 1.);
        phone.renderer_mut().set_ui_size(Some((logical.0 as u32, logical.1 as u32)));
        phone.renderer_mut().set_ui(&draw, &mut BankSource { bank: &mut bank, catalog: client.catalog() });
        let rgba = phone.render(&camera, &Environment::default()).unwrap();
        write_png(&path.with_extension("mobile.png"), 1688, 780, &rgba).unwrap();
    }
    problems.extend(bank.missing().map(|t| format!("missing texture {t}")));
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}
