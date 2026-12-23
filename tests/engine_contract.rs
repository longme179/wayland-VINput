use std::collections::HashSet;

use wayland_vinput::config::DaemonConfig;
use wayland_vinput::engine::{BackspaceOutcome, MacroTable, TelexEngine, TextDiff};
use wayland_vinput::engines::{
    DeliveryKind, ENGINE_VI_TELEX, EngineAction, EngineKey, EngineRegistry, EngineTapKey,
};

fn apply_diff(screen: &mut String, diff: &TextDiff) {
    for _ in 0..diff.backspaces {
        screen.pop();
    }
    screen.push_str(&diff.text);
}

fn apply_trait_action(action: &EngineAction, fallback_ch: Option<char>, screen: &mut String) {
    match action {
        EngineAction::PassThrough => {
            if let Some(ch) = fallback_ch {
                screen.push(ch);
            }
        }
        EngineAction::Swallow => {}
        EngineAction::EmitDiff(diff) => apply_diff(screen, diff),
        EngineAction::CommitUnicode(text) => screen.push_str(text),
        EngineAction::EmitDiffAndKeyTap { diff, .. } => apply_diff(screen, diff),
    }
}

#[test]
fn registered_descriptors_are_valid_unique_and_instantiable() {
    let descriptors = EngineRegistry::known_descriptors();
    let ids = EngineRegistry::known_ids();
    assert!(!descriptors.is_empty());
    assert_eq!(descriptors.len(), ids.len());

    let mut seen_ids = HashSet::new();
    for (desc, &known_id) in descriptors.iter().zip(ids.iter()) {
        assert!(!desc.id.is_empty());
        assert!(!desc.short_badge.is_empty());
        assert!(!desc.display_name.is_empty());
        assert_eq!(desc.id, known_id);
        assert!(
            seen_ids.insert(desc.id),
            "duplicate registered engine id: {}",
            desc.id
        );
        assert!(EngineRegistry::is_known_engine(desc.id));
        assert_eq!(EngineRegistry::descriptor_for(desc.id), Some(*desc));

        let engine = EngineRegistry::instantiate(desc.id, &DaemonConfig::default())
            .expect("registered engine must instantiate");
        assert_eq!(engine.descriptor(), *desc);
    }

    assert!(seen_ids.contains(ENGINE_VI_TELEX));
    assert!(!EngineRegistry::is_known_engine("nonexistent-engine"));
    assert_eq!(EngineRegistry::descriptor_for("nonexistent-engine"), None);
    assert!(EngineRegistry::instantiate("nonexistent-engine", &DaemonConfig::default()).is_none());

    let vi_desc = EngineRegistry::descriptor_for(ENGINE_VI_TELEX).expect("vi-telex descriptor");
    assert_eq!(vi_desc.short_badge, "VI");
    assert_eq!(vi_desc.display_name, "Vietnamese (Telex)");
    assert_eq!(vi_desc.delivery, DeliveryKind::StaticXkb);
    assert!(!vi_desc.uses_candidates);
}

#[test]
fn all_registered_engines_obey_lifecycle_escape_flush_and_ascii_fuzz_contract() {
    let special_keys = [
        EngineKey::Backspace,
        EngineKey::Space,
        EngineKey::Enter { shift: false },
        EngineKey::Enter { shift: true },
        EngineKey::Tab { shift: false },
        EngineKey::Tab { shift: true },
        EngineKey::Up,
        EngineKey::Down,
        EngineKey::Left,
        EngineKey::Right,
        EngineKey::PageUp,
        EngineKey::PageDown,
        EngineKey::Escape,
    ];

    for desc in EngineRegistry::known_descriptors() {
        let cfg = DaemonConfig::default();
        let mut engine = EngineRegistry::instantiate(desc.id, &cfg)
            .expect("registered engine must instantiate");

        assert!(!engine.is_composing());
        assert_eq!(engine.candidate_state(), None);

        for byte in 0x20u8..=0x7Eu8 {
            let ch = byte as char;
            let _ = engine.handle_key(EngineKey::Char(ch));
            if !desc.uses_candidates {
                assert_eq!(engine.candidate_state(), None);
            }
        }
        for key in special_keys {
            let _ = engine.handle_key(key);
            if !desc.uses_candidates {
                assert_eq!(engine.candidate_state(), None);
            }
        }

        for ch in "tuongwr".chars() {
            let _ = engine.handle_key(EngineKey::Char(ch));
        }
        let _ = engine.handle_key(EngineKey::Escape);
        assert!(
            !engine.is_composing(),
            "Escape must exit composing for {}",
            desc.id
        );
        assert_eq!(engine.candidate_state(), None);

        for ch in "vietej".chars() {
            let _ = engine.handle_key(EngineKey::Char(ch));
        }
        engine.flush();
        assert!(
            !engine.is_composing(),
            "flush() must exit composing for {}",
            desc.id
        );
        assert_eq!(engine.candidate_state(), None);

        if !desc.uses_candidates {
            assert_eq!(engine.select_candidate(0), None);
        }

        engine.reload_settings(&cfg);
    }
}

#[test]
fn vi_telex_input_engine_matches_direct_telex_engine_identically() {
    let mut cfg = DaemonConfig::default();
    cfg.macros.insert("ko".to_string(), "không".to_string());
    cfg.macros.insert("dc".to_string(), "được".to_string());

    let mut registry = EngineRegistry::from_config(&cfg);
    let mut direct = TelexEngine::with_options(cfg.macro_table(), cfg.restore_double_tone_undo);

    let sequences = [
        "tuongwr ",
        "vietej ",
        "nguoiwf ",
        "dduowcj ",
        "tieengs ",
        "hoaf ",
        "thuys ",
        "giuowngf ",
        "quyeenf ",
        "Vietej ",
        "DDuowcj ",
        "dodongj ",
        "duowngfd ",
        "dadngf ",
        "hoawcj ",
        "thics ",
        "thuocsf ",
        "user ",
        "window ",
        "does ",
        "buffer ",
        "coffee ",
        "return ",
        "struct ",
        "aaa ",
        "ddd ",
        "ww ",
        "ass ",
        "asz ",
        "aszz ",
        "ko ",
        "Ko ",
        "KO ",
        "dc ",
        "  ...123",
    ];

    for seq in sequences {
        let mut trait_screen = String::new();
        let mut direct_screen = String::new();
        let engine = registry
            .get_mut(ENGINE_VI_TELEX)
            .expect("vi-telex registered");
        engine.flush();
        direct.flush();

        for ch in seq.chars() {
            let key = match ch {
                ' ' => EngineKey::Space,
                '\n' => EngineKey::Enter { shift: false },
                '\t' => EngineKey::Tab { shift: false },
                other => EngineKey::Char(other),
            };
            let action = engine.handle_key(key);
            apply_trait_action(&action, Some(ch), &mut trait_screen);

            if ch.is_ascii_alphabetic() || ch.is_ascii_digit() || ch == '_' {
                let diff = direct.feed_char(ch);
                apply_diff(&mut direct_screen, &diff);
            } else if direct.is_composing() {
                let diff = direct.feed_boundary(ch);
                apply_diff(&mut direct_screen, &diff);
            } else {
                direct.flush();
                direct_screen.push(ch);
            }

            assert_eq!(
                trait_screen, direct_screen,
                "screen mismatch for seq={seq:?} after {ch:?}"
            );
            assert_eq!(
                engine.is_composing(),
                direct.is_composing(),
                "composing mismatch for seq={seq:?} after {ch:?}"
            );
        }
    }

    let engine = registry
        .get_mut(ENGINE_VI_TELEX)
        .expect("vi-telex registered");
    engine.flush();
    direct.flush();

    let mut trait_screen = String::new();
    let mut direct_screen = String::new();
    for ch in "hoaf".chars() {
        apply_trait_action(
            &engine.handle_key(EngineKey::Char(ch)),
            Some(ch),
            &mut trait_screen,
        );
        apply_diff(&mut direct_screen, &direct.feed_char(ch));
    }
    let bs_action = engine.handle_key(EngineKey::Backspace);
    let direct_bs = direct.feed_backspace();
    assert_eq!(
        bs_action,
        match direct_bs.clone() {
            BackspaceOutcome::EmitDiff(diff) => EngineAction::EmitDiff(diff),
            BackspaceOutcome::PassThrough | BackspaceOutcome::RestoredPreviousWord => {
                EngineAction::PassThrough
            }
        }
    );
    apply_trait_action(&bs_action, None, &mut trait_screen);
    if let BackspaceOutcome::EmitDiff(diff) = direct_bs {
        apply_diff(&mut direct_screen, &diff);
    }
    assert_eq!(trait_screen, "hò");
    assert_eq!(trait_screen, direct_screen);

    engine.flush();
    direct.flush();
    for ch in "tuongwr".chars() {
        let _ = engine.handle_key(EngineKey::Char(ch));
        let _ = direct.feed_char(ch);
    }
    let _ = engine.handle_key(EngineKey::Space);
    let _ = direct.feed_boundary(' ');
    assert_eq!(
        engine.handle_key(EngineKey::Backspace),
        EngineAction::PassThrough
    );
    assert_eq!(
        direct.feed_backspace(),
        BackspaceOutcome::RestoredPreviousWord
    );
    assert!(engine.is_composing());
    assert!(direct.is_composing());

    for (key, expected_tap_key) in [
        (EngineKey::Enter { shift: true }, EngineTapKey::Enter),
        (EngineKey::Tab { shift: true }, EngineTapKey::Tab),
    ] {
        engine.flush();
        for ch in "use".chars() {
            let _ = engine.handle_key(EngineKey::Char(ch));
        }
        assert_eq!(
            engine.handle_key(key),
            EngineAction::EmitDiffAndKeyTap {
                diff: TextDiff {
                    backspaces: 1,
                    text: "se".to_string(),
                },
                key: expected_tap_key,
                shift: true,
            }
        );
        assert!(!engine.is_composing());
        assert_eq!(engine.handle_key(key), EngineAction::PassThrough);
    }

    for nav in [
        EngineKey::Left,
        EngineKey::Right,
        EngineKey::Up,
        EngineKey::Down,
        EngineKey::PageUp,
        EngineKey::PageDown,
        EngineKey::Escape,
    ] {
        for ch in "xin".chars() {
            let _ = engine.handle_key(EngineKey::Char(ch));
        }
        assert!(engine.is_composing());
        assert_eq!(engine.handle_key(nav), EngineAction::PassThrough);
        assert!(!engine.is_composing());
    }
}

#[test]
fn engine_registry_validates_normalization_and_reloads_settings() {
    assert!(EngineRegistry::normalize_enabled_engines(&[]).is_err());
    assert!(EngineRegistry::normalize_enabled_engines(&["".to_string()]).is_err());
    assert!(EngineRegistry::normalize_enabled_engines(&["   ".to_string()]).is_err());
    assert!(EngineRegistry::normalize_enabled_engines(&["unknown".to_string()]).is_err());
    assert_eq!(
        EngineRegistry::normalize_enabled_engines(&[
            " vi-telex ".to_string(),
            "vi-telex".to_string(),
        ]),
        Ok(vec![ENGINE_VI_TELEX.to_string()])
    );

    let mut cfg = DaemonConfig::default();
    let mut registry = EngineRegistry::from_config(&cfg);
    assert!(registry.get(ENGINE_VI_TELEX).is_some());
    assert!(registry.get("nonexistent").is_none());

    cfg.macros.insert("vn".to_string(), "Việt Nam".to_string());
    cfg.restore_double_tone_undo = true;
    registry.reload_settings(&cfg);

    let engine = registry.get_mut(ENGINE_VI_TELEX).expect("vi-telex loaded");
    let mut screen = String::new();
    for ch in "vn ".chars() {
        let key = if ch == ' ' {
            EngineKey::Space
        } else {
            EngineKey::Char(ch)
        };
        apply_trait_action(&engine.handle_key(key), Some(ch), &mut screen);
    }
    assert_eq!(screen, "Việt Nam ");

    let mut coffee_screen = String::new();
    for ch in "coffee ".chars() {
        let key = if ch == ' ' {
            EngineKey::Space
        } else {
            EngineKey::Char(ch)
        };
        apply_trait_action(&engine.handle_key(key), Some(ch), &mut coffee_screen);
    }
    assert_eq!(coffee_screen, "coffee ");

    let mut macros = MacroTable::new();
    macros.insert("dc", "được");
    assert_eq!(macros.entries().get("dc").map(String::as_str), Some("được"));
}
