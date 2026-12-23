use wayland_vinput::config::DaemonConfig;
use wayland_vinput::context::WindowContext;
use wayland_vinput::engines::zh_pinyin::segmenter::{
    VALID_SYLLABLES, format_preedit, is_syllable_prefix, is_valid_syllable, segment_pinyin,
};
use wayland_vinput::engines::zh_pinyin::{DESCRIPTOR, ENGINE_ZH_PINYIN, PAGE_SIZE, ZhPinyinEngine};
use wayland_vinput::engines::{
    DeliveryKind, ENGINE_VI_TELEX, EngineAction, EngineKey, EngineRegistry, InputEngine,
};
use wayland_vinput::injector::keymap::{
    EVDEV_BACKSPACE, EVDEV_ENTER, EVDEV_ESC, EVDEV_SPACE, lookup_char,
};
use wayland_vinput::router::{InputRouter, OutputOp};
use wayland_vinput::types::{AppProfile, ModifierMask};

fn feed_chars(engine: &mut ZhPinyinEngine, text: &str) {
    for ch in text.chars() {
        assert_eq!(engine.handle_key(EngineKey::Char(ch)), EngineAction::Swallow);
    }
}

fn router_tap_evdev(
    router: &mut InputRouter,
    code: u16,
    engine_id: Option<&str>,
    profile: AppProfile,
    ops: &mut Vec<OutputOp>,
) {
    router.handle_key_for_engine(code, 1, ModifierMask::NONE, engine_id, profile, ops);
    router.handle_key_for_engine(code, 0, ModifierMask::NONE, engine_id, profile, ops);
}

fn router_type_text(
    router: &mut InputRouter,
    text: &str,
    engine_id: Option<&str>,
    profile: AppProfile,
) -> Vec<OutputOp> {
    let mut ops = Vec::new();
    for ch in text.chars() {
        let code = lookup_char(ch)
            .unwrap_or_else(|| panic!("missing evdev code for {ch:?}"))
            .evdev_code;
        router_tap_evdev(router, code, engine_id, profile, &mut ops);
    }
    ops
}

fn apply_output_ops(ops: &[OutputOp], screen: &mut String) {
    for op in ops {
        match op {
            OutputOp::VkDiff {
                backspaces, text, ..
            } => {
                for _ in 0..*backspaces {
                    screen.pop();
                }
                screen.push_str(text);
            }
            OutputOp::UnicodeCommit(text) => screen.push_str(text),
            OutputOp::VkKeyTap { .. } | OutputOp::UinputKey { .. } => {}
        }
    }
}

#[test]
fn segmenter_handles_standard_apostrophe_umlaut_and_dp_backtracking_cases() {
    assert!(VALID_SYLLABLES.windows(2).all(|w| w[0] < w[1]));
    for syl in ["lv", "nv", "lve", "nve", "lue", "nue", "zhong", "guo", "ni", "hao"] {
        assert!(is_valid_syllable(syl), "missing valid syllable {syl}");
    }
    assert!(is_syllable_prefix("zh"));
    assert!(is_syllable_prefix("zho"));
    assert!(!is_syllable_prefix("v"));

    let cases: &[(&str, &[&str], &str)] = &[
        ("nihao", &["ni", "hao"], "ni'hao"),
        ("zhongguo", &["zhong", "guo"], "zhong'guo"),
        ("xi'an", &["xi", "an"], "xi'an"),
        ("xian", &["xian"], "xian"),
        ("lv", &["lv"], "lv"),
        ("nv", &["nv"], "nv"),
        ("lve", &["lve"], "lve"),
        ("nve", &["nve"], "nve"),
        ("nihaoshijie", &["ni", "hao", "shi", "jie"], "ni'hao'shi'jie"),
        ("nanguo", &["nan", "guo"], "nan'guo"),
        ("rengong", &["ren", "gong"], "ren'gong"),
        ("kanguo", &["kan", "guo"], "kan'guo"),
        ("fangong", &["fan", "gong"], "fan'gong"),
        ("zho", &["zho"], "zho"),
        ("zhongg", &["zhong", "g"], "zhong'g"),
        ("xi'", &["xi"], "xi'"),
    ];

    for &(raw, expected_tokens, expected_preedit) in cases {
        let tokens = segment_pinyin(raw);
        let texts: Vec<&str> = tokens.iter().map(|t| t.text.as_str()).collect();
        assert_eq!(texts, expected_tokens, "segment mismatch for {raw:?}");
        assert_eq!(
            format_preedit(raw, &tokens),
            expected_preedit,
            "preedit mismatch for {raw:?}"
        );
    }

    let non_ascii = segment_pinyin("nü你好");
    assert_eq!(non_ascii.len(), 4);
    assert_eq!(non_ascii[1].text, "ü");
    assert_eq!(non_ascii[2].text, "你");
}

#[test]
fn zh_pinyin_top_phrases_umlauts_prefixes_and_abbreviations_rank_accurately() {
    assert_eq!(DESCRIPTOR.id, ENGINE_ZH_PINYIN);
    assert_eq!(DESCRIPTOR.short_badge, "ZH");
    assert_eq!(DESCRIPTOR.display_name, "Chinese (Pinyin)");
    assert_eq!(DESCRIPTOR.delivery, DeliveryKind::UnicodeCommit);
    assert!(DESCRIPTOR.uses_candidates);

    let mut engine = ZhPinyinEngine::new();

    let top_phrases = [
        ("nihao", "你好"),
        ("zhongguo", "中国"),
        ("xiexie", "谢谢"),
        ("shijie", "世界"),
        ("beijing", "北京"),
        ("shanghai", "上海"),
        ("yuenan", "越南"),
        ("zhongwen", "中文"),
        ("hanyu", "汉语"),
        ("diannao", "电脑"),
        ("pengyou", "朋友"),
        ("gongzuo", "工作"),
        ("xuexi", "学习"),
        ("shenme", "什么"),
        ("meiyou", "没有"),
        ("xihuan", "喜欢"),
        ("shurufa", "输入法"),
        ("xi'an", "西安"),
        ("nv", "女"),
        ("lve", "略"),
        ("lue", "略"),
        ("nve", "虐"),
        ("nue", "虐"),
        ("celve", "策略"),
        ("celue", "策略"),
    ];

    for (pinyin, expected) in top_phrases {
        engine.flush();
        feed_chars(&mut engine, pinyin);
        let state = engine
            .candidate_state()
            .unwrap_or_else(|| panic!("expected candidate state for {pinyin:?}"));
        assert_eq!(
            state.candidates.first().map(String::as_str),
            Some(expected),
            "expected {expected:?} at #1 for {pinyin:?}, got {:?}",
            state.candidates
        );
    }

    engine.flush();
    feed_chars(&mut engine, "lv");
    let lv_cands = engine.candidate_state().expect("lv state").candidates;
    assert!(lv_cands.iter().any(|c| c == "绿"), "lv missing 绿: {lv_cands:?}");
    assert!(lv_cands.iter().any(|c| c == "旅"), "lv missing 旅: {lv_cands:?}");

    engine.flush();
    feed_chars(&mut engine, "xian");
    let xian_cands = engine.candidate_state().expect("xian state").candidates;
    assert!(
        xian_cands.iter().any(|c| c == "先"),
        "xian missing 先: {xian_cands:?}"
    );
    assert!(
        xian_cands.iter().any(|c| c == "西安"),
        "xian missing 西安 on page 1: {xian_cands:?}"
    );

    engine.flush();
    feed_chars(&mut engine, "xi'an");
    let xian_sep = engine.candidate_state().expect("xi'an state").candidates;
    assert_eq!(xian_sep.first().map(String::as_str), Some("西安"));
    assert!(
        !xian_sep.iter().any(|c| c == "先"),
        "explicit xi'an must not include single-syllable 先: {xian_sep:?}"
    );

    for (abbr, expected) in [("nh", "你好"), ("zg", "中国"), ("bj", "北京"), ("xx", "谢谢")] {
        engine.flush();
        feed_chars(&mut engine, abbr);
        let cands = engine.candidate_state().expect("abbr state").candidates;
        assert!(
            cands.iter().any(|c| c == expected),
            "abbreviation {abbr:?} missing {expected:?} on page 1: {cands:?}"
        );
    }

    engine.flush();
    feed_chars(&mut engine, "zh");
    let zh_cands = engine.candidate_state().expect("zh state").candidates;
    assert!(zh_cands.iter().any(|c| c == "中"), "zh missing 中: {zh_cands:?}");
    assert!(zh_cands.iter().any(|c| c == "这"), "zh missing 这: {zh_cands:?}");

    engine.flush();
    feed_chars(&mut engine, "zho");
    let zho_cands = engine.candidate_state().expect("zho state").candidates;
    assert_eq!(zho_cands.first().map(String::as_str), Some("中"));
    assert!(zho_cands.iter().any(|c| c == "周"), "zho missing 周: {zho_cands:?}");

    engine.flush();
    feed_chars(&mut engine, "zhongg");
    let zhongg_cands = engine.candidate_state().expect("zhongg state").candidates;
    assert_eq!(zhongg_cands.first().map(String::as_str), Some("中国"));
}

#[test]
fn zh_pinyin_selection_pagination_navigation_backspace_escape_enter_and_click() {
    let mut engine = ZhPinyinEngine::new();
    assert!(!engine.is_composing());
    assert_eq!(engine.candidate_state(), None);
    assert_eq!(engine.handle_key(EngineKey::Space), EngineAction::PassThrough);
    assert_eq!(
        engine.handle_key(EngineKey::Backspace),
        EngineAction::PassThrough
    );
    assert_eq!(engine.handle_key(EngineKey::Escape), EngineAction::PassThrough);
    assert_eq!(
        engine.handle_key(EngineKey::Enter { shift: false }),
        EngineAction::PassThrough
    );
    assert_eq!(
        engine.handle_key(EngineKey::Char('1')),
        EngineAction::PassThrough
    );
    assert_eq!(engine.select_candidate(0), None);

    feed_chars(&mut engine, "nihao");
    assert_eq!(
        engine.handle_key(EngineKey::Char('1')),
        EngineAction::CommitUnicode("你好".to_string())
    );
    assert!(!engine.is_composing());
    assert_eq!(engine.candidate_state(), None);

    feed_chars(&mut engine, "zhongguo");
    assert_eq!(
        engine.handle_key(EngineKey::Space),
        EngineAction::CommitUnicode("中国".to_string())
    );
    assert!(!engine.is_composing());

    feed_chars(&mut engine, "xi'an");
    assert_eq!(
        engine.handle_key(EngineKey::Enter { shift: false }),
        EngineAction::CommitUnicode("xian".to_string())
    );
    assert!(!engine.is_composing());

    feed_chars(&mut engine, "beijing");
    assert_eq!(
        engine.handle_key(EngineKey::Enter { shift: true }),
        EngineAction::CommitUnicode("beijing".to_string())
    );
    assert!(!engine.is_composing());

    feed_chars(&mut engine, "shi");
    let page0 = engine.candidate_state().expect("shi page 0");
    assert_eq!(page0.engine_id, ENGINE_ZH_PINYIN);
    assert_eq!(page0.preedit, "shi");
    assert_eq!(page0.page, 0);
    assert_eq!(page0.selected, 0);
    assert_eq!(page0.candidates.len(), PAGE_SIZE);
    assert!(page0.total_pages >= 2);

    assert_eq!(engine.handle_key(EngineKey::Char('-')), EngineAction::Swallow);
    assert_eq!(engine.candidate_state().expect("clamped page 0").page, 0);

    assert_eq!(engine.handle_key(EngineKey::Char('=')), EngineAction::Swallow);
    let page1 = engine.candidate_state().expect("shi page 1");
    assert_eq!(page1.page, 1);
    assert_eq!(page1.selected, 0);
    assert_ne!(page1.candidates, page0.candidates);

    assert_eq!(engine.handle_key(EngineKey::PageUp), EngineAction::Swallow);
    assert_eq!(engine.candidate_state().expect("back to page 0").page, 0);

    assert_eq!(engine.handle_key(EngineKey::PageDown), EngineAction::Swallow);
    assert_eq!(engine.candidate_state().expect("forward to page 1").page, 1);

    let chosen_on_page1 = page1.candidates[1].clone();
    assert_eq!(
        engine.handle_key(EngineKey::Char('2')),
        EngineAction::CommitUnicode(chosen_on_page1)
    );
    assert!(!engine.is_composing());

    feed_chars(&mut engine, "shi");
    assert_eq!(engine.handle_key(EngineKey::Up), EngineAction::Swallow);
    assert_eq!(engine.candidate_state().expect("clamped top").selected, 0);

    for expected_sel in 1..PAGE_SIZE {
        assert_eq!(engine.handle_key(EngineKey::Down), EngineAction::Swallow);
        let st = engine.candidate_state().expect("down move");
        assert_eq!(st.page, 0);
        assert_eq!(st.selected, expected_sel);
    }

    assert_eq!(engine.handle_key(EngineKey::Down), EngineAction::Swallow);
    let wrapped_next = engine.candidate_state().expect("wrap to page 1");
    assert_eq!(wrapped_next.page, 1);
    assert_eq!(wrapped_next.selected, 0);

    assert_eq!(engine.handle_key(EngineKey::Up), EngineAction::Swallow);
    let wrapped_prev = engine.candidate_state().expect("wrap back to page 0");
    assert_eq!(wrapped_prev.page, 0);
    assert_eq!(wrapped_prev.selected, PAGE_SIZE - 1);

    let highlighted = wrapped_prev.candidates[PAGE_SIZE - 1].clone();
    assert_eq!(
        engine.handle_key(EngineKey::Space),
        EngineAction::CommitUnicode(highlighted)
    );
    assert!(!engine.is_composing());

    feed_chars(&mut engine, "shijie");
    let st = engine.candidate_state().expect("shijie state");
    let second = st.candidates[1].clone();
    assert_eq!(
        engine.select_candidate(1),
        Some(EngineAction::CommitUnicode(second))
    );
    assert!(!engine.is_composing());

    feed_chars(&mut engine, "ni");
    assert_eq!(engine.handle_key(EngineKey::Backspace), EngineAction::Swallow);
    assert_eq!(engine.candidate_state().expect("after 1 bs").preedit, "n");
    assert_eq!(engine.handle_key(EngineKey::Backspace), EngineAction::Swallow);
    assert!(!engine.is_composing());
    assert_eq!(engine.candidate_state(), None);

    feed_chars(&mut engine, "zhongguo");
    assert_eq!(engine.handle_key(EngineKey::Escape), EngineAction::Swallow);
    assert!(!engine.is_composing());
    assert_eq!(engine.candidate_state(), None);

    feed_chars(&mut engine, "vvv");
    let empty_cands = engine.candidate_state().expect("gibberish state");
    assert!(empty_cands.candidates.is_empty());
    assert_eq!(
        engine.handle_key(EngineKey::Space),
        EngineAction::CommitUnicode("vvv".to_string())
    );
    assert!(!engine.is_composing());
}

#[test]
fn zh_pinyin_partial_consumption_leaves_remaining_preedit_and_candidates() {
    let mut engine = ZhPinyinEngine::new();
    feed_chars(&mut engine, "nihaoshijie");

    let initial = engine.candidate_state().expect("nihaoshijie state");
    assert_eq!(initial.preedit, "ni'hao'shi'jie");
    assert_eq!(initial.candidates[0], "你好世界");
    let nihao_idx = initial
        .candidates
        .iter()
        .position(|c| c == "你好")
        .expect("你好 must be offered as prefix candidate");

    assert_eq!(
        engine.select_candidate(nihao_idx),
        Some(EngineAction::CommitUnicode("你好".to_string()))
    );
    assert!(engine.is_composing());

    let remainder = engine.candidate_state().expect("remaining shijie state");
    assert_eq!(remainder.preedit, "shi'jie");
    assert_eq!(remainder.candidates[0], "世界");

    assert_eq!(
        engine.handle_key(EngineKey::Space),
        EngineAction::CommitUnicode("世界".to_string())
    );
    assert!(!engine.is_composing());
    assert_eq!(engine.candidate_state(), None);

    feed_chars(&mut engine, "nihao'shijie");
    let with_sep = engine.candidate_state().expect("nihao'shijie state");
    let sep_nihao_idx = with_sep
        .candidates
        .iter()
        .position(|c| c == "你好")
        .expect("你好 prefix with apostrophe");
    assert_eq!(
        engine.select_candidate(sep_nihao_idx),
        Some(EngineAction::CommitUnicode("你好".to_string()))
    );
    let after_sep = engine.candidate_state().expect("remainder after apostrophe");
    assert_eq!(after_sep.preedit, "shi'jie");
    assert_eq!(after_sep.candidates[0], "世界");
}

#[test]
fn interleaved_vi_zh_vi_router_flow_has_zero_interference() {
    let cfg = DaemonConfig {
        enabled_engines: vec![ENGINE_VI_TELEX.to_string(), ENGINE_ZH_PINYIN.to_string()],
        ..DaemonConfig::default()
    };
    let mut ctx = WindowContext::new(cfg.clone());
    assert_eq!(ctx.active_engine(), Some(ENGINE_VI_TELEX));
    assert_eq!(ctx.cycle_active_engine(), Some(ENGINE_ZH_PINYIN));
    assert_eq!(ctx.cycle_active_engine(), None);
    assert_eq!(ctx.cycle_active_engine(), Some(ENGINE_VI_TELEX));

    let mut router = InputRouter::from_config(&cfg);
    assert!(!router.uses_candidates(Some(ENGINE_VI_TELEX)));
    assert!(router.uses_candidates(Some(ENGINE_ZH_PINYIN)));

    let mut screen = String::new();
    for ch in "tieengs vieetj ".chars() {
        let ops = router_type_text(&mut router, &ch.to_string(), Some(ENGINE_VI_TELEX), AppProfile::StandardVi);
        assert_eq!(router.candidate_state(Some(ENGINE_VI_TELEX)), None);
        assert!(
            ops.iter().all(|op| !matches!(op, OutputOp::UnicodeCommit(_))),
            "vi-telex must never emit UnicodeCommit: {ops:?}"
        );
        apply_output_ops(&ops, &mut screen);
    }
    assert_eq!(screen, "tiếng việt ");

    let zh_preedit_ops = router_type_text(
        &mut router,
        "nihao",
        Some(ENGINE_ZH_PINYIN),
        AppProfile::StandardVi,
    );
    assert!(
        zh_preedit_ops.is_empty(),
        "Pinyin composition must swallow keys without emitting text yet: {zh_preedit_ops:?}"
    );
    let zh_state = router
        .candidate_state(Some(ENGINE_ZH_PINYIN))
        .expect("zh candidate state");
    assert_eq!(zh_state.preedit, "ni'hao");
    assert_eq!(zh_state.candidates[0], "你好");
    assert_eq!(router.candidate_state(Some(ENGINE_VI_TELEX)), None);

    let zh_commit_ops = router_type_text(
        &mut router,
        "1",
        Some(ENGINE_ZH_PINYIN),
        AppProfile::StandardVi,
    );
    assert_eq!(zh_commit_ops, vec![OutputOp::UnicodeCommit("你好".to_string())]);
    assert_eq!(router.candidate_state(Some(ENGINE_ZH_PINYIN)), None);
    apply_output_ops(&zh_commit_ops, &mut screen);
    assert_eq!(screen, "tiếng việt 你好");

    let mut idle_zh_ops = Vec::new();
    for code in [EVDEV_BACKSPACE, EVDEV_SPACE, EVDEV_ENTER, EVDEV_ESC] {
        router_tap_evdev(
            &mut router,
            code,
            Some(ENGINE_ZH_PINYIN),
            AppProfile::StandardVi,
            &mut idle_zh_ops,
        );
    }
    assert!(
        idle_zh_ops
            .iter()
            .all(|op| matches!(op, OutputOp::UinputKey { .. })),
        "idle zh-pinyin special keys must pass through uinput: {idle_zh_ops:?}"
    );

    let _ = router_type_text(
        &mut router,
        "shijie",
        Some(ENGINE_ZH_PINYIN),
        AppProfile::StandardVi,
    );
    let mut click_ops = Vec::new();
    assert!(router.select_candidate(
        Some(ENGINE_ZH_PINYIN),
        0,
        AppProfile::StandardVi,
        &mut click_ops,
    ));
    assert_eq!(click_ops, vec![OutputOp::UnicodeCommit("世界".to_string())]);
    apply_output_ops(&click_ops, &mut screen);
    assert_eq!(screen, "tiếng việt 你好世界");

    let vi_after_ops = router_type_text(
        &mut router,
        "dodongj ",
        Some(ENGINE_VI_TELEX),
        AppProfile::StandardVi,
    );
    assert_eq!(router.candidate_state(Some(ENGINE_VI_TELEX)), None);
    assert!(
        vi_after_ops
            .iter()
            .all(|op| !matches!(op, OutputOp::UnicodeCommit(_)))
    );
    apply_output_ops(&vi_after_ops, &mut screen);
    assert_eq!(screen, "tiếng việt 你好世界động ");

    let registry = EngineRegistry::from_config(&DaemonConfig::default());
    assert!(registry.get(ENGINE_VI_TELEX).is_some());
    assert!(registry.get(ENGINE_ZH_PINYIN).is_none());
}

#[test]
fn zh_pinyin_punctuation_uppercase_zero_and_cleaned_dictionary() {
    let mut engine = ZhPinyinEngine::new();

    let composing_punct = [
        (',', "你好，"),
        ('.', "你好。"),
        ('?', "你好？"),
        ('!', "你好！"),
        (';', "你好；"),
        (':', "你好："),
        ('(', "你好（"),
        (')', "你好）"),
        ('<', "你好《"),
        ('>', "你好》"),
        ('\\', "你好、"),
        ('"', "你好“"),
        ('"', "你好”"),
        ('0', "你好0"),
        ('A', "你好A"),
        ('Z', "你好Z"),
    ];
    for (ch, expected) in composing_punct {
        feed_chars(&mut engine, "nihao");
        assert_eq!(
            engine.handle_key(EngineKey::Char(ch)),
            EngineAction::CommitUnicode(expected.to_string()),
            "composing punctuation/key {ch:?}"
        );
        assert!(!engine.is_composing());
    }

    engine.flush();
    let idle_punct = [
        (',', "，"),
        ('.', "。"),
        ('?', "？"),
        ('!', "！"),
        (';', "；"),
        (':', "："),
        ('(', "（"),
        (')', "）"),
        ('<', "《"),
        ('>', "》"),
        ('\\', "、"),
        ('"', "“"),
        ('"', "”"),
    ];
    for (ch, expected) in idle_punct {
        assert_eq!(
            engine.handle_key(EngineKey::Char(ch)),
            EngineAction::CommitUnicode(expected.to_string()),
            "idle punctuation {ch:?}"
        );
    }

    for passthrough in ['0', 'A', 'Z', '\''] {
        assert_eq!(
            engine.handle_key(EngineKey::Char(passthrough)),
            EngineAction::PassThrough,
            "idle key {passthrough:?} should pass through"
        );
    }

    let forbidden_variants: &[(&str, &[&str])] = &[
        ("shuo", &["說"]),
        ("gei", &["給"]),
        ("hou", &["後"]),
        ("dui", &["對", "隊", "対"]),
        ("lai", &["來"]),
        ("zhe", &["這"]),
        ("le", &["樂", "楽"]),
        ("de", &["徳"]),
        ("gan", &["咁"]),
    ];
    for &(syl, forbidden) in forbidden_variants {
        engine.flush();
        feed_chars(&mut engine, syl);
        let page1 = engine.candidate_state().expect("page1 state").candidates;
        for &bad in forbidden {
            assert!(
                !page1.iter().any(|c| c == bad),
                "Traditional/Kanji variant {bad:?} leaked into page 1 for {syl:?}: {page1:?}"
            );
        }
    }

    let everyday_phrases = [
        ("shide", "是的"),
        ("weixin", "微信"),
        ("zaoan", "早安"),
        ("wanan", "晚安"),
        ("keyi", "可以"),
        ("zenme", "怎么"),
        ("weishenme", "为什么"),
        ("meiguanxi", "没关系"),
        ("buhaoyisi", "不好意思"),
        ("zhende", "真的"),
    ];
    for (pinyin, expected) in everyday_phrases {
        engine.flush();
        feed_chars(&mut engine, pinyin);
        let cands = engine.candidate_state().expect("phrase state").candidates;
        assert_eq!(
            cands.first().map(String::as_str),
            Some(expected),
            "expected {expected:?} at #1 for {pinyin:?}, got {cands:?}"
        );
    }

    engine.flush();
    feed_chars(&mut engine, "shide");
    let shide_cands = engine.candidate_state().expect("shide state").candidates;
    assert!(
        shide_cands.iter().any(|c| c == "使得"),
        "shide should keep secondary phrase 使得: {shide_cands:?}"
    );

    for (abbr, min_multi) in [("sh", 2usize), ("zh", 2), ("ch", 2)] {
        engine.flush();
        feed_chars(&mut engine, abbr);
        let page1 = engine.candidate_state().expect("abbr page1").candidates;
        let single_count = page1.iter().filter(|c| c.chars().count() == 1).count();
        let multi_count = page1.iter().filter(|c| c.chars().count() >= 2).count();
        assert!(
            single_count >= 1 && multi_count >= min_multi,
            "prefix {abbr:?} should interleave singles and >= {min_multi} phrases on page 1: {page1:?}"
        );
    }
}
