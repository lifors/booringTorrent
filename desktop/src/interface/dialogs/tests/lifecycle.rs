use super::*;

#[test]
fn ordinary_add_accepts_existing_and_new_labels_for_both_sources() {
    for magnet in [false, true] {
        for existing in [false, true] {
            let (mut app, mut commands) = crate::interface::tests::test_desktop();
            let existing_color = [40, 169, 177];
            {
                let mut view = app.view.lock().unwrap();
                view.rows[0].tag = Some("Фильмы".into());
                view.rows[0].tag_color = Some(existing_color);
            }
            let mut add = if magnet {
                Add::new(Source::Magnet {
                    uri: format!("magnet:?xt=urn:btih:{}", "a".repeat(40)),
                    name: None,
                })
            } else {
                torrent()
            };
            add.folder = Some(PathBuf::from("downloads"));
            add.start = false;
            app.dialogs.modal = Some(Dialog::Add(add));
            let ctx = egui::Context::default();
            crate::interface::configure(&ctx);
            let size = egui::vec2(1280.0, 1000.0);
            for i in 0..4 {
                let _ = render(&mut app, &ctx, i as f64 * 0.2, size, vec![]);
            }
            let position = |output: &egui::FullOutput, caption: &str| {
                output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Text(text) if text.galley.text() == caption => {
                            Some(text.visual_bounding_rect().center())
                        }
                        _ => None,
                    })
                    .unwrap_or_else(|| panic!("missing {caption}"))
            };
            if existing {
                let output = render(&mut app, &ctx, 1.0, size, vec![]);
                let _ = render(
                    &mut app,
                    &ctx,
                    1.1,
                    size,
                    click(position(&output, "Выбрать метку")),
                );
                let output = render(&mut app, &ctx, 1.3, size, vec![]);
                let _ = render(
                    &mut app,
                    &ctx,
                    1.4,
                    size,
                    click(position(&output, "Фильмы")),
                );
            } else {
                ctx.memory_mut(|memory| memory.request_focus(egui::Id::new("initial-torrent-tag")));
                let _ = render(
                    &mut app,
                    &ctx,
                    1.4,
                    size,
                    vec![egui::Event::Text("  Новая метка  ".into())],
                );
            }
            let expected = match &app.dialogs.modal {
                Some(Dialog::Add(add)) => add.tag.value().unwrap(),
                _ => panic!("add dialog closed while choosing a label"),
            };
            assert_eq!(
                expected.name,
                if existing {
                    "Фильмы"
                } else {
                    "Новая метка"
                }
            );
            if existing {
                assert_eq!(expected.color, existing_color);
            } else {
                assert!(
                    crate::tag_color::COLORS
                        .iter()
                        .any(|(color, _)| *color == expected.color)
                );
            }
            let _ = render(&mut app, &ctx, 1.6, size, vec![]);
            let output = render(&mut app, &ctx, 1.8, size, vec![]);
            let _ = render(
                &mut app,
                &ctx,
                2.0,
                size,
                click(position(&output, "Добавить")),
            );
            let actual = match commands.try_recv().unwrap() {
                Command::AddTorrent(_, _, false, _, tag) if !magnet => tag,
                Command::AddMagnet(_, _, false, _, tag) if magnet => tag,
                _ => panic!("wrong add command"),
            };
            assert_eq!(actual, Some(expected));
            assert!(commands.try_recv().is_err());
        }
    }
}

fn render(
    app: &mut Desktop,
    ctx: &egui::Context,
    time: f64,
    size: egui::Vec2,
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    ctx.run(
        egui::RawInput {
            time: Some(time),
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            events,
            ..Default::default()
        },
        |ctx| app.management_dialogs(ctx),
    )
}

fn click(pos: egui::Pos2) -> Vec<egui::Event> {
    vec![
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
    ]
}

fn rect(ctx: &egui::Context) -> egui::Rect {
    ctx.memory(|memory| {
        memory
            .area_rect(egui::Id::new("torrent-management"))
            .unwrap()
    })
}

fn dialog(kind: usize) -> Dialog {
    match kind {
        0 => Dialog::Add(torrent()),
        1 => {
            let mut add = torrent();
            add.quick = true;
            Dialog::Add(add)
        }
        2 => Dialog::Settings {
            settings: settings(3, false),
            error: None,
        },
        3 => Dialog::Safety {
            id: "test-torrent".into(),
            options: SafetyOptions::default(),
        },
        4 | 5 => Dialog::Remove {
            targets: vec![("test-torrent".into(), "Пример раздачи".into())],
            folder: (kind == 5).then(|| PathBuf::from("downloads")),
        },
        _ => Dialog::Tag {
            ids: vec!["test-torrent".into()],
            original: (kind == 7).then(|| "Фильмы".into()),
            text: "Фильмы".into(),
            color: [54, 140, 255],
            suggested: [54, 140, 255],
        },
    }
}

#[test]
fn every_dialog_recovers_after_close_reopen_and_viewport_resize() {
    let (mut app, mut commands) = crate::interface::tests::test_desktop();
    app.view.lock().unwrap().download_settings = settings(3, false);
    let ctx = egui::Context::default();
    crate::interface::configure(&ctx);
    let large = egui::vec2(1280.0, 812.0);
    let small = egui::vec2(640.0, 420.0);
    let mut time = 0.0;
    for kind in 0..8 {
        app.dialogs.modal = Some(dialog(kind));
        let mut settle = |app: &mut Desktop, size| {
            for _ in 0..8 {
                time += 0.2;
                let _ = render(app, &ctx, time, size, vec![]);
            }
            rect(&ctx)
        };
        let initial = settle(&mut app, large);
        assert!(initial.height() > 180.0, "dialog {kind}: {initial:?}");
        let compact = settle(&mut app, small);
        assert!(
            egui::Rect::from_min_size(egui::Pos2::ZERO, small).contains_rect(compact),
            "dialog {kind}: {compact:?}"
        );
        let restored = settle(&mut app, large);
        assert!(
            (restored.height() - initial.height()).abs() < 2.0,
            "dialog {kind} stayed shrunk: {initial:?} -> {restored:?}"
        );
        time += 0.2;
        let close = egui::pos2(restored.right() - 43.0, restored.top() + 43.0);
        let _ = render(&mut app, &ctx, time, large, click(close));
        assert!(
            app.dialogs.modal.is_none(),
            "cross did not close dialog {kind}"
        );
        assert!(
            (rect(&ctx).height() - initial.height()).abs() < 2.0,
            "closing cross collapsed dialog {kind}"
        );
        time += 0.3;
        let _ = render(&mut app, &ctx, time, large, vec![]);
        assert!(!app.dialogs.active());
        app.dialogs.modal = Some(dialog(kind));
        for _ in 0..24 {
            time += 0.02;
            let _ = render(&mut app, &ctx, time, large, vec![]);
        }
        assert!(
            (rect(&ctx).height() - initial.height()).abs() < 2.0,
            "reopened dialog {kind} shrank"
        );
        // Close before switching types to also exercise shared Area state.
        time += 0.2;
        let _ = render(&mut app, &ctx, time, large, click(close));
        time += 0.3;
        let _ = render(&mut app, &ctx, time, large, vec![]);
    }
    assert!(commands.try_recv().is_err());
}

#[test]
fn dismissal_fades_the_complete_frame_and_never_repeats_actions() {
    for close_by in ["Сохранить", "Отмена", "cross", "escape", "backdrop"] {
        let (mut app, mut commands) = crate::interface::tests::test_desktop();
        let ctx = egui::Context::default();
        crate::interface::configure(&ctx);
        ctx.style_mut(|style| style.animation_time = 0.16);
        app.dialogs.modal = Some(dialog(6));
        let size = egui::vec2(930.0, 697.0);
        for i in 0..4 {
            let _ = render(&mut app, &ctx, i as f64 * 0.2, size, vec![]);
        }
        let output = render(&mut app, &ctx, 1.0, size, vec![]);
        let body = rect(&ctx);
        let events = match close_by {
            "cross" => click(egui::pos2(body.right() - 43.0, body.top() + 43.0)),
            "backdrop" => click(egui::pos2(10.0, 10.0)),
            "escape" => vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            _ => click(
                output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Text(text) if text.galley.text() == close_by => {
                            Some(text.visual_bounding_rect().center())
                        }
                        _ => None,
                    })
                    .unwrap(),
            ),
        };
        let _ = render(&mut app, &ctx, 1.1, size, events);
        assert!(app.dialogs.modal.is_none(), "{close_by}");
        assert!(app.dialogs.closing.is_some(), "{close_by}");
        assert!(!app.can_add(), "input must remain blocked while fading");
        if close_by == "Сохранить" {
            assert!(matches!(commands.try_recv().unwrap(), Command::SetTag(..)));
        }
        fn frame_alpha(shape: &egui::Shape, width: f32) -> u8 {
            match shape {
                egui::Shape::Rect(shape) if (shape.rect.width() - width).abs() < 2.0 => {
                    shape.fill.a()
                }
                egui::Shape::Vec(shapes) => shapes
                    .iter()
                    .map(|shape| frame_alpha(shape, width))
                    .max()
                    .unwrap_or(0),
                _ => 0,
            }
        }
        let alpha = |output: &egui::FullOutput| {
            output
                .shapes
                .iter()
                .map(|shape| frame_alpha(&shape.shape, body.width()))
                .max()
                .unwrap_or(0)
        };
        let early = render(&mut app, &ctx, 1.12, size, vec![]);
        let late = render(&mut app, &ctx, 1.22, size, click(body.center()));
        assert!(
            alpha(&early) > alpha(&late) && alpha(&late) > 0,
            "{close_by}: {} -> {}",
            alpha(&early),
            alpha(&late)
        );
        assert!(late.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == "Цвет метки")));
        let _ = render(&mut app, &ctx, 1.3, size, vec![]);
        assert!(!app.dialogs.active());
        assert!(
            commands.try_recv().is_err(),
            "{close_by} repeated a command"
        );
    }
}

#[test]
fn reopening_starts_at_the_top_and_reduced_motion_closes_immediately() {
    let (mut app, _) = crate::interface::tests::test_desktop();
    {
        let mut view = app.view.lock().unwrap();
        let row = view.rows[0].clone();
        view.rows = (0..40)
            .map(|i| Row {
                id: format!("row-{i}"),
                tag: Some(format!("Длинная метка номер {i}")),
                ..row.clone()
            })
            .collect();
    }
    let ctx = egui::Context::default();
    crate::interface::configure(&ctx);
    ctx.style_mut(|style| style.animation_time = 0.0);
    let size = egui::vec2(640.0, 420.0);
    app.dialogs.modal = Some(dialog(6));
    for i in 0..5 {
        let _ = render(&mut app, &ctx, i as f64 * 0.2, size, vec![]);
    }
    let top_visible = |output: &egui::FullOutput| {
        output.shapes.iter().any(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == "Пустое поле снимает метку." => {
                shape.clip_rect.contains_rect(text.visual_bounding_rect())
            }
            _ => false,
        })
    };
    assert!(top_visible(&render(&mut app, &ctx, 1.0, size, vec![])));
    let _ = render(
        &mut app,
        &ctx,
        1.1,
        size,
        vec![
            egui::Event::PointerMoved(rect(&ctx).center()),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -1200.0),
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    for i in 0..10 {
        let _ = render(&mut app, &ctx, 1.2 + i as f64 * 0.1, size, vec![]);
    }
    assert!(!top_visible(&render(&mut app, &ctx, 2.3, size, vec![])));
    let bounds = rect(&ctx);
    let _ = render(
        &mut app,
        &ctx,
        2.4,
        size,
        click(egui::pos2(bounds.right() - 43.0, bounds.top() + 43.0)),
    );
    assert!(!app.dialogs.active());
    assert!(app.dialogs.closing.is_none());
    app.dialogs.modal = Some(dialog(6));
    for i in 0..5 {
        let _ = render(&mut app, &ctx, 2.5 + i as f64 * 0.1, size, vec![]);
    }
    assert!(top_visible(&render(&mut app, &ctx, 3.1, size, vec![])));
}
