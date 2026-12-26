use std::hint::black_box;
use std::time::Instant;

use wayland_vinput::engine::validator::{is_valid_syllable, is_valid_vi_prefix, syllable_count};
use wayland_vinput::engine::vowel::{
    BaseVowel, Letter, Tone, VowelShape, compose_vowel, decompose_vowel, find_tone_target,
};
use wayland_vinput::engine::{
    BackspaceOutcome, MacroTable, TelexEngine, TextDiff, compute_minimal_diff,
};
use wayland_vinput::injector::keymap::VI_ENTRIES;

fn apply_diff(screen: &mut String, diff: &TextDiff) {
    for _ in 0..diff.backspaces {
        screen.pop();
    }
    screen.push_str(&diff.text);
}

fn simulate_type(engine: &mut TelexEngine, input: &str) -> (String, Vec<TextDiff>) {
    let mut screen = String::new();
    let mut diffs = Vec::new();
    for ch in input.chars() {
        let diff = engine.feed_char(ch);
        apply_diff(&mut screen, &diff);
        diffs.push(diff);
    }
    (screen, diffs)
}

fn simulate_backspace(engine: &mut TelexEngine, screen: &mut String) -> BackspaceOutcome {
    let outcome = engine.feed_backspace();
    match &outcome {
        BackspaceOutcome::PassThrough | BackspaceOutcome::RestoredPreviousWord => {
            screen.pop();
        }
        BackspaceOutcome::EmitDiff(diff) => {
            apply_diff(screen, diff);
        }
    }
    outcome
}

fn type_word(input: &str) -> String {
    let mut engine = TelexEngine::new(MacroTable::new());
    simulate_type(&mut engine, input).0
}

fn type_word_with_restore(input: &str, restore_double_tone_undo: bool) -> String {
    let mut engine = TelexEngine::with_options(MacroTable::new(), restore_double_tone_undo);
    simulate_type(&mut engine, input).0
}

#[test]
fn vowel_tables_match_xkb_keymap_entries() {
    for entry in &VI_ENTRIES {
        if entry.lower == 'đ' {
            assert_eq!(entry.upper, 'Đ');
            continue;
        }
        let (base, shape, tone, upper) =
            decompose_vowel(entry.lower).expect("every VI_ENTRIES vowel must decompose");
        assert!(!upper);
        assert_eq!(compose_vowel(base, shape, tone, false), Some(entry.lower));
        assert_eq!(compose_vowel(base, shape, tone, true), Some(entry.upper));

        let (u_base, u_shape, u_tone, u_upper) =
            decompose_vowel(entry.upper).expect("upper VI_ENTRIES vowel must decompose");
        assert!(u_upper);
        assert_eq!((u_base, u_shape, u_tone), (base, shape, tone));
    }
}

#[test]
fn minimal_diff_exact_backspaces() {
    assert_eq!(
        compute_minimal_diff("tuong", "tưởng"),
        TextDiff {
            backspaces: 4,
            text: "ưởng".to_string(),
        }
    );
    assert_eq!(
        compute_minimal_diff("tương", "tưởng"),
        TextDiff {
            backspaces: 3,
            text: "ởng".to_string(),
        }
    );
    assert_eq!(compute_minimal_diff("abc", "abc"), TextDiff::empty());
}

#[test]
fn free_tone_placement_and_minimal_diffs() {
    let mut engine = TelexEngine::new(MacroTable::new());
    let (mut screen, _) = simulate_type(&mut engine, "tuong");
    assert_eq!(screen, "tuong");

    let diff_w = engine.feed_char('w');
    apply_diff(&mut screen, &diff_w);
    assert_eq!(
        diff_w,
        TextDiff {
            backspaces: 4,
            text: "ương".to_string(),
        }
    );
    assert_eq!(screen, "tương");

    let diff_r = engine.feed_char('r');
    apply_diff(&mut screen, &diff_r);
    assert_eq!(
        diff_r,
        TextDiff {
            backspaces: 3,
            text: "ởng".to_string(),
        }
    );
    assert_eq!(screen, "tưởng");

    let free_mark_cases = [
        ("tuowngr", "tưởng"),
        ("vietej", "việt"),
        ("nguoiwf", "người"),
        ("nguowif", "người"),
        ("dduowcj", "được"),
        ("dduocwj", "được"),
        ("tieengs", "tiếng"),
        ("muoons", "muốn"),
        ("xuaan", "xuân"),
        ("chuyeenr", "chuyển"),
        ("hoawcj", "hoặc"),
        ("hoacwj", "hoặc"),
        ("muaw", "mưa"),
        ("luawr", "lửa"),
        ("cuuws", "cứu"),
        ("guiwr", "gửi"),
        ("quawng", "quăng"),
        ("quowf", "quờ"),
        ("ngoao", "ngoao"),
        ("ngoeof", "ngoèo"),
        ("ngoawnf", "ngoằn"),
        ("ngueechj", "nguệch"),
        ("khuya", "khuya"),
        ("khuyur", "khuỷu"),
        ("booong", "boong"),
        ("xooong", "xoong"),
        ("cooongs", "coóng"),
    ];
    let tone_replacement_cases = [("asf", "à"), ("thuyfs", "thuý")];
    let new_style_tone_cases = [
        ("hoaf", "hoà"),
        ("hoef", "hoè"),
        ("thuys", "thuý"),
        ("uyr", "uỷ"),
        ("toaf", "toà"),
        ("loef", "loè"),
        ("huyr", "huỷ"),
        ("quaf", "quà"),
        ("quas", "quá"),
        ("quys", "quý"),
        ("queen", "quên"),
        ("quyeenf", "quyền"),
        ("quyeenr", "quyển"),
        ("quyr", "quỷ"),
        ("quoocs", "quốc"),
        ("giar", "giả"),
        ("giaf", "già"),
        ("giof", "giò"),
        ("giowf", "giờ"),
        ("gif", "gì"),
        ("giuwx", "giữ"),
        ("giuwax", "giữa"),
        ("giuowngf", "giường"),
    ];
    let case_preservation_cases = [
        ("Vietej", "Việt"),
        ("VIETEJ", "VIỆT"),
        ("DDuowcj", "Được"),
        ("Hoaf", "Hoà"),
        ("THUYS", "THUÝ"),
    ];

    for (keys, expected) in free_mark_cases
        .into_iter()
        .chain(tone_replacement_cases)
        .chain(new_style_tone_cases)
        .chain(case_preservation_cases)
    {
        assert_eq!(type_word(keys), expected, "keys={keys}");
        assert_eq!(
            type_word(&format!("{keys} ")),
            format!("{expected} "),
            "with boundary keys={keys}"
        );
    }
}

#[test]
fn dynamic_tone_movement_step_by_step() {
    let mut engine = TelexEngine::new(MacroTable::new());
    let mut screen = String::new();
    let steps = [
        ('t', "t"),
        ('i', "ti"),
        ('s', "tí"),
        ('e', "tié"),
        ('e', "tiế"),
        ('n', "tiến"),
        ('g', "tiếng"),
    ];
    for (ch, expected) in steps {
        let diff = engine.feed_char(ch);
        apply_diff(&mut screen, &diff);
        assert_eq!(screen, expected, "after typing {ch:?}");
        assert_eq!(engine.current_text(), expected);
    }
}

#[test]
fn double_key_undo_behavior() {
    let cases = [
        ("aaa", "aa"),
        ("eee", "ee"),
        ("ooo", "oo"),
        ("ddd", "dd"),
        ("aww", "aw"),
        ("oww", "ow"),
        ("uww", "uw"),
        ("ww", "w"),
        ("ass", "as"),
        ("aff", "af"),
        ("arr", "ar"),
        ("axx", "ax"),
        ("ajj", "aj"),
        ("asz", "a"),
        ("aszz", "az"),
    ];

    for (keys, expected) in cases {
        assert_eq!(type_word(keys), expected, "mid-word undo keys={keys}");
        assert_eq!(
            type_word(&format!("{keys} ")),
            format!("{expected} "),
            "boundary undo keys={keys}"
        );
    }
}

#[test]
fn mid_word_explicit_undo_and_restore_double_key_option() {
    let default_cases = [
        ("loook ", "look "),
        ("look ", "look "),
        ("turrn ", "turn "),
        ("TURRN ", "TURN "),
        ("tesst ", "test "),
        ("besst ", "best "),
        ("lasst ", "last "),
        ("herre ", "here "),
        ("carrd ", "card "),
        ("usser ", "user "),
        ("casse ", "case "),
        ("bassic ", "basic "),
        ("ressult ", "result "),
        ("beffore ", "before "),
        ("deffine ", "define "),
        ("verry ", "very "),
        ("herro ", "hero "),
        ("carring ", "caring "),
        ("manaage ", "manage "),
        ("beneefit ", "benefit "),
        ("teneet ", "tenet "),
        ("general ", "general "),
        ("monoopoly ", "monopoly "),
        ("canaada ", "canada "),
        ("powwer ", "power "),
        ("off ", "of "),
        ("offf ", "off "),
        ("wword ", "word "),
        ("dddata ", "ddata "),
        ("booong ", "boong "),
        ("cooongs ", "coóng "),
        ("wow ", "wow "),
        ("wowk ", "wowk "),
        ("uowwk ", "uowk "),
        ("basis ", "basis "),
        ("sorrry ", "sorry "),
        ("cofffee ", "coffee "),
        ("bufffer ", "buffer "),
        ("offfice ", "office "),
        ("isssue ", "issue "),
        ("bowwwow ", "bowwow "),
        ("veneeer ", "veneer "),
        ("cocooon ", "cocoon "),
        ("Loook ", "Look "),
        ("Turrn ", "Turn "),
        ("Wword ", "Word "),
        ("Dddata ", "Ddata "),
    ];
    for (keys, expected) in default_cases {
        assert_eq!(
            type_word(keys),
            expected,
            "default (restore=false) failed for {keys:?}"
        );
    }

    let restore_true_cases = [
        ("loook ", "look "),
        ("wword ", "word "),
        ("dddata ", "ddata "),
        ("booong ", "boong "),
        ("cooongs ", "coóng "),
        ("wow ", "wow "),
        ("basis ", "basis "),
        ("coffee ", "coffee "),
        ("cofffee ", "coffee "),
        ("buffer ", "buffer "),
        ("office ", "office "),
        ("issue ", "issue "),
        ("sorry ", "sorry "),
        ("turrn ", "turrn "),
    ];
    for (keys, expected) in restore_true_cases {
        assert_eq!(
            type_word_with_restore(keys, true),
            expected,
            "restore=true failed for {keys:?}"
        );
    }

    let mut engine = TelexEngine::new(MacroTable::new());
    assert!(!engine.restore_double_tone_undo());
    assert_eq!(simulate_type(&mut engine, "cofffee ").0, "coffee ");
    assert_eq!(simulate_type(&mut engine, "turrn ").0, "turn ");
    assert_eq!(simulate_type(&mut engine, "usser ").0, "user ");
    engine.set_restore_double_tone_undo(true);
    assert!(engine.restore_double_tone_undo());
    assert_eq!(simulate_type(&mut engine, "coffee ").0, "coffee ");
    assert_eq!(simulate_type(&mut engine, "turrn ").0, "turrn ");
    assert_eq!(simulate_type(&mut engine, "pass ").0, "pass ");
    engine.set_restore_double_tone_undo(false);
    assert_eq!(simulate_type(&mut engine, "turrn ").0, "turn ");
    assert_eq!(simulate_type(&mut engine, "usser ").0, "user ");
}

#[test]
fn p25_audit_t1_t2_t4_fixes() {
    let t1_english_words = [
        "buffer",
        "coffee",
        "office",
        "offer",
        "effect",
        "effort",
        "different",
        "password",
        "issue",
        "suffix",
        "diff",
        "pass",
        "bass",
        "chess",
        "err",
        "off",
        "mass",
        "less",
        "mess",
        "boss",
        "loss",
        "toss",
        "miss",
        "kiss",
    ];
    for word in t1_english_words {
        let input = format!("{word} ");
        assert_eq!(
            type_word_with_restore(&input, true),
            input,
            "T1 restore=true failed for {word:?}"
        );
    }

    assert_eq!(type_word("loook "), "look ");
    assert_eq!(type_word("turrn "), "turn ");
    assert_eq!(type_word("thiss "), "this ");
    assert_eq!(type_word("herre "), "here ");

    let t2_standalone = [
        ("aa ", "â "),
        ("Aa ", "Â "),
        ("aw ", "ă "),
        ("Aw ", "Ă "),
        ("dd ", "đ "),
        ("Dd ", "Đ "),
        ("ee ", "ê "),
        ("oo ", "ô "),
        ("ow ", "ơ "),
        ("uw ", "ư "),
        ("aaa ", "aa "),
        ("aww ", "aw "),
        ("ddd ", "dd "),
    ];
    for (keys, expected) in t2_standalone {
        assert_eq!(type_word(keys), expected, "T2 failed for {keys:?}");
    }

    let t4_mixed = [
        ("test123 ", "test123 "),
        ("there's ", "there's "),
        ("don't ", "don't "),
        ("foo_bar ", "foo_bar "),
        ("_bar ", "_bar "),
        ("123test ", "123test "),
        ("'tooi' ", "'tôi' "),
        ("tooi, ", "tôi, "),
        ("tooi. ", "tôi. "),
    ];
    for (keys, expected) in t4_mixed {
        assert_eq!(type_word(keys), expected, "T4 failed for {keys:?}");
    }
}

#[test]
fn p28_backspace_unlocks_raw_locked_when_valid_vi_prefix() {
    let mut macros = MacroTable::new();
    macros.insert("dc", "được");
    macros.insert("vn", "Việt Nam");

    let run_seq = |seq: &str| -> String {
        let mut engine = TelexEngine::new(macros.clone());
        let mut screen = String::new();
        for ch in seq.chars() {
            if ch == '\x08' {
                simulate_backspace(&mut engine, &mut screen);
            } else {
                let diff = engine.feed_char(ch);
                apply_diff(&mut screen, &diff);
            }
        }
        screen
    };

    assert_eq!(run_seq("coanf\x08\x08\x08nf "), "còn ");
    assert_eq!(run_seq("coafn\x08\x08\x08nf "), "còn ");
    assert_eq!(run_seq("khoogn \x08\x08\x08\x08\x08oong "), "không ");
    assert_eq!(run_seq("khoogn \x08\x08\x08\x08ong "), "không ");
    assert_eq!(run_seq("book\x08"), "boo");
    assert_eq!(run_seq("book\x08t "), "boot ");
    assert_eq!(run_seq("test123\x08\x08\x08\x08\x08en "), "tên ");
    assert_eq!(run_seq("turrn\x08\x08\x08wongr "), "tưởng ");
    assert_eq!(run_seq("dc \x08\x08c "), "được ");
    assert_eq!(run_seq("vn \x08\x08"), "Việt Na");
}

#[test]
fn free_order_d_stroke_and_english_safety() {
    let mut engine = TelexEngine::new(MacroTable::new());
    let mut screen = String::new();
    let trace = [
        ('d', 0usize, "d", "d"),
        ('o', 0, "o", "do"),
        ('d', 2, "đo", "đo"),
        ('o', 1, "ô", "đô"),
        ('n', 0, "n", "đôn"),
        ('g', 0, "g", "đông"),
        ('j', 3, "ộng", "động"),
    ];
    for (ch, expected_bs, expected_text, expected_screen) in trace {
        let diff = engine.feed_char(ch);
        assert_eq!(
            diff,
            TextDiff {
                backspaces: expected_bs,
                text: expected_text.to_string(),
            },
            "step diff mismatch after {ch:?}"
        );
        apply_diff(&mut screen, &diff);
        assert_eq!(screen, expected_screen, "screen mismatch after {ch:?}");
        assert_eq!(engine.current_text(), expected_screen);
    }
    let space_diff = engine.feed_boundary(' ');
    assert_eq!(
        space_diff,
        TextDiff {
            backspaces: 0,
            text: " ".to_string(),
        }
    );
    apply_diff(&mut screen, &space_diff);
    assert_eq!(screen, "động ");
    assert!(!engine.is_composing());

    let free_order_cases = [
        ("ddoongj", "động"),
        ("doongdj", "động"),
        ("doongjd", "động"),
        ("duowngfd", "đường"),
        ("duongdwf", "đường"),
        ("did", "đi"),
        ("dangd", "đang"),
        ("diendej", "điện"),
        ("Dodongj", "Động"),
        ("DODONGJ", "ĐỘNG"),
    ];
    for (keys, expected) in free_order_cases {
        assert_eq!(type_word(keys), expected, "mid-word keys={keys:?}");
        assert_eq!(
            type_word(&format!("{keys} ")),
            format!("{expected} "),
            "boundary keys={keys:?}"
        );
    }

    let mut undo_engine = TelexEngine::new(MacroTable::new());
    let (mut undo_screen, _) = simulate_type(&mut undo_engine, "dong ");
    assert_eq!(undo_screen, "dong ");
    assert_eq!(
        simulate_backspace(&mut undo_engine, &mut undo_screen),
        BackspaceOutcome::RestoredPreviousWord
    );
    assert_eq!(undo_screen, "dong");
    let diff_d = undo_engine.feed_char('d');
    apply_diff(&mut undo_screen, &diff_d);
    assert_eq!(undo_screen, "đong");
    let diff_o = undo_engine.feed_char('o');
    apply_diff(&mut undo_screen, &diff_o);
    assert_eq!(undo_screen, "đông");
    let diff_j = undo_engine.feed_char('j');
    apply_diff(&mut undo_screen, &diff_j);
    assert_eq!(undo_screen, "động");
    let diff_sp = undo_engine.feed_boundary(' ');
    apply_diff(&mut undo_screen, &diff_sp);
    assert_eq!(undo_screen, "động ");

    let explicit_undo_default = [
        ("ddd ", "dd "),
        ("dddata ", "ddata "),
        ("dodd ", "dod "),
        ("doddo ", "dodo "),
        ("doddge ", "dodge "),
        ("daddy ", "dady "),
        ("dadddy ", "daddy "),
    ];
    for (keys, expected) in explicit_undo_default {
        assert_eq!(
            type_word(keys),
            expected,
            "restore=false undo failed for {keys:?}"
        );
    }

    let explicit_undo_restore = [
        ("ddd ", "dd "),
        ("dddata ", "ddata "),
        ("dodd ", "dod "),
        ("daddy ", "daddy "),
    ];
    for (keys, expected) in explicit_undo_restore {
        assert_eq!(
            type_word_with_restore(keys, true),
            expected,
            "restore=true undo failed for {keys:?}"
        );
    }

    let tone_active_d_undo = [
        ("dosdd ", "dosdd "),
        ("dangsdd ", "dangsdd "),
        ("dosdde ", "dosdde "),
    ];
    for (keys, expected) in tone_active_d_undo {
        assert_eq!(
            type_word(keys),
            expected,
            "tone-active d undo (restore=false) failed for {keys:?}"
        );
        assert_eq!(
            type_word_with_restore(keys, true),
            expected,
            "tone-active d undo (restore=true) failed for {keys:?}"
        );
    }

    let english_d_words = [
        "dodge",
        "dead",
        "died",
        "decide",
        "decode",
        "demand",
        "depend",
        "decade",
        "deduct",
        "dandelion",
        "defended",
        "defender",
        "duyd",
    ];
    for word in english_d_words {
        let input = format!("{word} ");
        assert_eq!(
            type_word(&input),
            input,
            "English safety (restore=false) failed for {word:?}"
        );
        assert_eq!(
            type_word_with_restore(&input, true),
            input,
            "English safety (restore=true) failed for {word:?}"
        );
    }
}

#[test]
fn commit_boundary_handles_empty_plain_restore_and_macro() {
    let mut macros = MacroTable::new();
    macros.insert("ko", "không");
    let mut engine = TelexEngine::new(macros);

    assert_eq!(engine.commit_boundary('\n'), TextDiff::empty());

    let (mut screen, _) = simulate_type(&mut engine, "xin");
    assert_eq!(engine.commit_boundary('\n'), TextDiff::empty());
    assert!(!engine.is_composing());
    assert_eq!(engine.feed_backspace(), BackspaceOutcome::PassThrough);

    screen.clear();
    let (mut screen, _) = simulate_type(&mut engine, "use");
    assert_eq!(screen, "ué");
    let diff = engine.commit_boundary('\n');
    apply_diff(&mut screen, &diff);
    assert_eq!(diff, TextDiff { backspaces: 1, text: "se".to_string() });
    assert_eq!(screen, "use");
    assert!(!engine.is_composing());

    let (mut screen, _) = simulate_type(&mut engine, "ko");
    assert_eq!(screen, "ko");
    let diff = engine.commit_boundary('\t');
    apply_diff(&mut screen, &diff);
    assert_eq!(
        diff,
        TextDiff {
            backspaces: 1,
            text: "hông".to_string(),
        }
    );
    assert_eq!(screen, "không");
    assert!(!engine.is_composing());
    assert_eq!(engine.feed_backspace(), BackspaceOutcome::PassThrough);
}

#[test]
fn smart_english_auto_restore_required_list() {
    let required_default = [
        "user", "window", "does", "case", "base", "use", "new", "saw", "raw", "linux",
        "server", "return", "async", "struct", "where", "write", "which",
        "while", "world", "power", "flower", "browser", "keyboard", "wayland", "firefox",
        "chrome", "studio", "before", "source", "course", "double",
        "string", "stream", "system", "memory", "switch", "cursor", "screen", "scroll",
        "focus", "profile", "config", "socket", "daemon", "engine", "parser", "module",
        "thread", "signal", "status", "toggle", "button", "delete", "insert", "update",
        "create", "remove", "search", "filter", "render", "layout", "margin", "border",
        "shadow", "radius", "device", "kernel", "driver", "folder", "binary", "target",
        "format", "verify", "result", "option", "vector", "wow", "swiss", "tariff",
    ];

    for word in required_default {
        let input = format!("{word} ");
        let got = type_word(&input);
        assert_eq!(got, input, "English auto-restore failed for {word:?}");
    }

    let double_tone_words = [
        ("buffer", "bufffer"),
        ("issue", "isssue"),
        ("coffee", "cofffee"),
        ("office", "offfice"),
        ("sorry", "sorrry"),
    ];
    for (word, telex_3tap) in double_tone_words {
        let expected = format!("{word} ");
        assert_eq!(
            type_word_with_restore(&expected, true),
            expected,
            "restore=true failed for {word:?}"
        );
        assert_eq!(
            type_word(&format!("{telex_3tap} ")),
            expected,
            "3-tap Telex failed for {telex_3tap:?}"
        );
    }
}

#[test]
fn english_corpus_500_words_accuracy() {
    let corpus = [
        "about", "above", "abstract", "accept", "access", "account", "action", "active", "actual", "adapter",
        "address", "admin", "advance", "after", "again", "against", "agent", "agree", "ahead", "alert",
        "alias", "align", "alloc", "allow", "almost", "alone", "along", "alpha", "already", "alter",
        "always", "among", "amount", "anchor", "android", "angle", "animate", "another", "answer", "anyone",
        "apache", "append", "apple", "apply", "archive", "area", "arena", "argue", "around", "array",
        "arrow", "assert", "asset", "assign", "assist", "assume", "async", "atomic", "attach", "attack",
        "attempt", "audio", "audit", "author", "auto", "avail", "avatar", "avoid", "await", "awake",
        "award", "aware", "away", "awesome", "backend", "backup", "badge", "balance", "banner", "barrel",
        "base", "basic", "batch", "battery", "battle", "beacon", "before", "begin", "behave", "behind",
        "below", "bench", "benefit", "better", "between", "beyond", "binary", "binding", "bitmap", "black",
        "blade", "blank", "blast", "blend", "block", "blood", "board", "bonus", "book", "boolean",
        "boost", "boot", "border", "borrow", "bottle", "bottom", "bounce", "bound", "branch", "brand",
        "break", "bridge", "brief", "bright", "bring", "broad", "broken", "broker", "browse", "browser",
        "brush", "bubble", "bucket", "budget", "buffer", "build", "builder", "built", "bundle", "burden",
        "burger", "button", "buyer", "bypass", "bytes", "cable", "cache", "cached", "caller", "camera",
        "cancel", "canvas", "cargo", "carpet", "carry", "case", "cases", "catch", "cause", "center",
        "central", "chain", "chair", "chance", "change", "channel", "chapter", "charge", "chart", "check",
        "checker", "cherry", "choice", "choose", "chrome", "chunk", "cipher", "circle", "circuit", "citizen",
        "claim", "clamp", "class", "classic", "clause", "clean", "cleanup", "clear", "click", "client",
        "climb", "clippy", "clock", "clone", "close", "closed", "closer", "closure", "cloud", "cluster",
        "coach", "coast", "codec", "coffee", "cohort", "collect", "college", "color", "column", "combat",
        "combo", "command", "comment", "commit", "common", "compact", "compare", "compile", "complex", "compose",
        "compute", "concat", "concept", "concern", "cond", "config", "confirm", "connect", "console", "const",
        "contact", "contain", "content", "context", "control", "convert", "cookie", "cool", "copied", "copper",
        "corner", "correct", "counter", "country", "couple", "course", "cover", "craft", "crash", "create",
        "creator", "credit", "critical", "cross", "crowd", "crown", "crude", "crypto", "crystal", "culture",
        "current", "cursor", "curve", "custom", "cycle", "daemon", "daily", "damage", "danger", "dark",
        "dashed", "data", "dataset", "date", "dealer", "debate", "debug", "decade", "decide", "decimal",
        "deck", "declare", "decode", "decoder", "default", "defect", "defend", "defer", "define", "degree",
        "delay", "delete", "deliver", "delta", "demand", "demo", "dense", "density", "depend", "deploy",
        "depth", "derive", "descent", "desert", "design", "desire", "desk", "desktop", "detail", "detect",
        "device", "devote", "dialog", "differ", "digest", "digit", "digital", "dinner", "direct", "dirty",
        "disable", "discard", "discover", "discuss", "disk", "dispatch", "display", "dispose", "dist", "divide",
        "docker", "doctor", "document", "does", "domain", "donate", "double", "doubt", "down", "draft",
        "drain", "drama", "draw", "drawer", "dream", "dress", "drift", "drill", "drink", "drive",
        "driver", "drop", "dropped", "dual", "dump", "duplex", "durable", "during", "dust", "duty",
        "dynamic", "eager", "early", "earth", "easier", "easily", "east", "echo", "edge", "edit",
        "editor", "effect", "effort", "either", "elastic", "elder", "elect", "element", "elevate", "email",
        "embed", "emerge", "emit", "emitter", "empire", "employ", "empty", "enable", "encode", "encoder",
        "encrypt", "ending", "energy", "enforce", "engage", "engine", "enhance", "enjoy", "enough", "ensure",
        "enter", "entire", "entity", "entry", "enum", "environ", "epoch", "equal", "equip", "erase",
        "error", "escape", "essay", "estate", "eval", "evdev", "event", "ever", "every", "evict",
        "exact", "exam", "example", "exceed", "excel", "except", "excess", "exclude", "exec", "execute",
        "exempt", "exist", "exit", "expand", "expect", "expense", "expert", "expire", "explain", "export",
        "expose", "express", "extend", "extern", "extra", "extract", "fabric", "facade", "face", "factor",
        "factory", "fail", "failed", "failure", "fair", "faith", "fall", "false", "family", "famous",
        "fancy", "fast", "faster", "fatal", "father", "fault", "favor", "feature", "federal", "feed",
        "feel", "fellow", "female", "fence", "fetch", "fiber", "field", "fifth", "fifty", "fight",
        "figure", "file", "files", "fill", "film", "filter", "final", "finance", "find", "finder",
        "finger", "finish", "finite", "fire", "firefox", "firm", "first", "fiscal", "fixed", "fixture",
        "flag", "flags", "flame", "flash", "flat", "flavor", "fleet", "flesh", "flex", "flight",
        "flip", "float", "flood", "floor", "flow", "flower", "fluid", "flush", "focus", "fold",
        "folder", "follow", "font", "food", "foot", "force", "foreign", "forest", "forever", "forget",
        "fork", "form", "format", "former", "formula", "forth", "fortune", "forum", "forward", "found",
        "founder", "four", "fourth", "frame", "frank", "fraud", "free", "freedom", "freeze", "fresh",
        "friend", "from", "front", "frozen", "fruit", "fuel", "full", "fully", "func", "fund",
        "future", "gadget", "gain", "galaxy", "gallery", "game", "garden", "gateway", "gather", "gauge",
        "gear", "gender", "general", "generic", "genome", "gentle", "gesture", "getter", "ghost", "giant",
        "gift", "given", "glad", "glass", "global", "globe", "glory", "gloss", "glow", "glyph",
        "goal", "gold", "golden", "good", "google", "govern", "grab", "grace", "grade", "grain",
        "grand", "grant", "graph", "graphic", "grasp", "grass", "grave", "gravity", "gray", "great",
        "green", "grid", "grief", "grill", "grind", "grip", "gross", "ground", "group", "grow",
        "growth", "guard", "guess", "guest", "guide", "guild", "guilt", "guitar", "gutter", "habit",
        "hack", "hacker", "half", "hall", "halt", "handle", "handler", "happen", "happy", "harbor",
        "hard", "hardly", "harm", "hash", "has", "haste", "hatch", "have", "haven", "hazard",
        "head", "header", "health", "heap", "hear", "heart", "heat", "heavy", "hedge", "height",
        "hello", "help", "helper", "hence", "hero", "hidden", "hide", "high", "higher", "highly",
        "hint", "hire", "history", "hold", "holder", "hole", "holiday", "hollow", "home", "honest",
        "honor", "hook", "hope", "horizon", "horror", "horse", "host", "hotel", "hour", "house",
        "hover", "however", "huge", "human", "humble", "humor", "hundred", "hunger", "hunt", "hurry",
        "hurt", "hybrid", "hyper", "icon", "idea", "ideal", "ident", "idle", "ignore", "image",
        "imagine", "impact", "import", "impose", "improve", "impulse", "inbox", "inch", "include", "income",
        "indeed", "index", "indian", "induce", "infant", "infer", "infix", "inform", "infra", "ingest",
        "init", "initial", "inject", "injury", "inline", "inner", "input", "inquire", "insert", "inside",
        "insight", "insist", "inspect", "install", "instant", "instead", "intact", "intake", "integer", "intend",
        "intent", "intern", "into", "intro", "invade", "invalid", "invent", "invert", "invest", "invite",
        "invoke", "inward", "iron", "island", "isolate", "issue", "item", "iter", "iterate", "itself",
        "jacket", "java", "jersey", "joint", "joke", "journal", "journey", "joyful", "judge", "juice",
        "jump", "jungle", "junior", "jury", "just", "justice", "justify", "keep", "keeper", "kernel",
        "key", "keyboard", "keycode", "keymap", "keyword", "kick", "kill", "kind", "king", "kingdom",
        "kitchen", "knee", "knife", "knock", "knot", "know", "known", "label", "labor", "lack",
        "ladder", "lady", "lake", "lambda", "lamp", "land", "lane", "laptop", "large", "larger",
        "laser", "last", "latch", "late", "latency", "later", "latest", "latter", "launch", "layer",
        "layout", "lazy", "lead", "leader", "leaf", "league", "leak", "lean", "leap", "learn",
        "lease", "least", "leather", "leave", "lecture", "ledger", "left", "legacy", "legal", "legend",
        "lemon", "length", "lens", "lesson", "letter", "level", "lever", "lexer", "liable", "liberal",
        "liberty", "library", "license", "life", "lift", "light", "like", "likely", "limit", "limited",
        "line", "linear", "link", "linked", "linker", "linux", "liquid", "list", "listen", "literal",
        "little", "live", "lively", "liver", "load", "loader", "loan", "lobby", "local", "locate",
        "lock", "locked", "locker", "lodge", "loft", "log", "logger", "logic", "logical", "login",
        "logo", "logout", "lone", "lonely", "long", "longer", "look", "lookup", "loop", "loose",
        "lord", "lose", "loses", "loss", "lost", "loud", "lounge", "love", "lovely", "lover",
        "lower", "loyal", "luck", "lucky", "lumber", "lunch", "luxury", "lyric", "machine", "macro",
        "magic", "magnet", "mail", "main", "major", "make", "maker", "male", "mall", "manage",
        "manager", "mandate", "manner", "manual", "many", "map", "mapper", "mapping", "marble", "march",
        "margin", "marine", "mark", "marker", "market", "markup", "marry", "mask", "master", "match",
        "mate", "matrix", "matter", "mature", "maximum", "maybe", "mayor", "meal", "mean", "meaning",
        "measure", "meat", "medal", "media", "median", "medical", "medium", "meet", "meeting", "member",
        "memcpy", "memory", "mental", "mention", "menu", "mercy", "mere", "merely", "merge", "merger",
        "merit", "mesh", "message", "metal", "meter", "method", "metric", "micro", "middle", "might",
        "migrate", "mild", "mile", "milk", "mill", "million", "mind", "mine", "mineral", "minimal",
        "minimum", "mining", "minor", "mint", "minus", "minute", "miracle", "mirror", "misery", "missile",
        "mission", "mistake", "mix", "mixed", "mixer", "mixture", "mobile", "mock", "mode", "model",
        "modem", "modern", "modest", "modify", "module", "modulo", "moment", "money", "monitor", "monkey",
        "month", "mood", "moral", "more", "morning", "mortal", "most", "mostly", "mother", "motion",
        "motive", "motor", "mount", "mouse", "mouth", "move", "movie", "moving", "much", "multi",
        "murder", "muscle", "museum", "music", "musical", "must", "mutable", "mutate", "mutex", "mutual",
        "myself", "mystery", "myth", "nail", "naive", "naked", "name", "named", "namely", "narrow",
        "nation", "native", "natural", "nature", "naval", "near", "nearby", "nearly", "neat", "neck",
        "need", "needle", "negate", "neither", "neon", "nephew", "nerve", "nest", "nested", "network",
        "neural", "neutral", "never", "new", "newly", "news", "next", "nice", "niche", "nick",
        "night", "nine", "ninety", "ninth", "noble", "node", "noise", "noisy", "nominal", "none",
        "noodle", "noon", "norm", "normal", "north", "nose", "notable", "note", "nothing", "notice",
        "notify", "notion", "noun", "novel", "nowhere", "nuclear", "null", "number", "numeric", "nurse",
        "object", "oblige", "obscure", "observe", "obtain", "obvious", "occur", "ocean", "octal", "octave",
        "odd", "offend", "offer", "office", "officer", "offline", "offset", "often", "okay", "older",
        "olive", "omega", "omit", "once", "onion", "online", "only", "onset", "onto", "opaque",
        "open", "opened", "opener", "opening", "opera", "operate", "opinion", "oppose", "optic", "optimal",
        "option", "oracle", "orange", "orbit", "order", "ordered", "organ", "organic", "orient", "origin",
        "orphan", "other", "ought", "ounce", "ours", "outcome", "outdoor", "outer", "outfit", "outlet",
        "outline", "output", "outrage", "outside", "oval", "oven", "over", "overall", "overlap", "overlay",
        "owner", "oxygen", "pace", "pack", "package", "packed", "packet", "pad", "padded", "padding",
        "paddle", "page", "pager", "paid", "pain", "paint", "painter", "pair", "palace", "pale",
        "palm", "panel", "panic", "paper", "parade", "parcel", "pardon", "parent", "park", "parse",
        "parser", "part", "partial", "partly", "partner", "party", "passage", "passive", "past", "paste",
        "patch", "patent", "path", "patient", "patrol", "patron", "pattern", "pause", "pave", "payload",
        "payment", "peace", "peach", "peak", "peanut", "pearl", "peasant", "pedal", "peer", "penalty",
        "pencil", "pending", "penny", "people", "pepper", "percent", "perfect", "perform", "perhaps", "period",
        "permit", "persist", "person", "phase", "phone", "photo", "phrase", "physics", "piano", "pick",
        "picker", "pickle", "picture", "piece", "pier", "pierce", "pigeon", "pile", "pill", "pillar",
        "pillow", "pilot", "pinch", "pine", "pink", "pinned", "pint", "pioneer", "pipe", "piped",
        "pirate", "pistol", "pitch", "pivot", "pixel", "pixmap", "pizza", "place", "placed", "plain",
        "plan", "plane", "planet", "plank", "planned", "planner", "plant", "plasma", "plastic", "plate",
        "plaza", "plea", "plead", "please", "pledge", "plenty", "plot", "plow", "plug", "plugin",
        "plunge", "plural", "plus", "pocket", "podcast", "poem", "poet", "poetry", "point", "pointer",
        "poison", "poke", "polar", "pole", "police", "policy", "polish", "polite", "poll", "poller",
        "polling", "polygon", "pond", "pool", "pooled", "poor", "poorly", "pop", "popup", "porch",
        "pork", "port", "portal", "porter", "portion", "pose", "posit", "post", "postal", "poster",
        "potato", "potent", "pottery", "pouch", "pound", "pour", "powder", "power", "pragma", "praise",
        "pray", "prayer", "preach", "predict", "prefer", "prefix", "prelude", "premier", "premise", "premium",
        "prepare", "present", "preset", "press", "presume", "pretend", "pretty", "prev", "prevail", "prevent",
        "preview", "price", "pride", "priest", "primary", "prime", "prince", "print", "printer", "prior",
        "prism", "prison", "privacy", "private", "prize", "probe", "problem", "proc", "proceed", "process",
        "produce", "product", "profile", "profit", "program", "project", "promise", "promote", "prompt", "prone",
        "proof", "proper", "propose", "prose", "protect", "protein", "protest", "proto", "proud", "prove",
        "proven", "provide", "proxy", "prune", "public", "publish", "puddle", "pull", "pulled", "pulse",
        "pump", "punch", "punish", "pupil", "puppet", "puppy", "pure", "purely", "purge", "purple",
        "purpose", "purse", "pursue", "push", "pushed", "pusher", "puzzle", "python", "quad", "quaint",
        "qualify", "quality", "quantum", "quarter", "quartz", "queen", "query", "quest", "queue", "queued",
        "quick", "quickly", "quiet", "quilt", "quit", "quite", "quiz", "quota", "quote", "quoted",
        "rabbit", "race", "racial", "rack", "radar", "radial", "radio", "radius", "raft", "rage",
        "raid", "rail", "railway", "rain", "rainbow", "raise", "raised", "rake", "rally", "ramp",
        "ranch", "random", "range", "ranged", "ranger", "rank", "ranked", "rapid", "rapidly", "rare",
        "rarely", "rash", "rate", "rated", "rather", "rating", "ratio", "raw", "razor", "reach",
        "react", "reactor", "read", "reader", "readily", "reading", "ready", "real", "reality", "realize",
        "really", "realm", "reap", "rear", "reason", "rebel", "reboot", "rebuild", "recall", "receipt",
        "receive", "recent", "recipe", "reckon", "record", "recover", "rect", "recycle", "red", "redeem",
        "reduce", "reducer", "redux", "reed", "reef", "reel", "refine", "reflect", "reform", "refresh",
        "refuge", "refund", "refusal", "refuse", "regain", "regard", "regex", "regime", "region", "regret",
        "regular", "reign", "reject", "relate", "related", "relax", "relay", "release", "rely", "remain",
        "remake", "remark", "remedy", "remind", "remit", "remote", "removal", "remove", "removed", "rename",
        "render", "renew", "rent", "rental", "repair", "repay", "repeat", "replace", "replay", "reply",
        "report", "repose", "request", "require", "rescue", "reserve", "reset", "reside", "resign", "resist",
        "resolve", "resort", "respect", "respond", "rest", "restore", "result", "resume", "retail", "retain",
        "retire", "retreat", "retry", "return", "reuse", "reveal", "revenge", "revenue", "reverse", "review",
        "revise", "revival", "revive", "revolt", "reward", "rewrite", "rhythm", "ribbon", "rice", "rich",
        "ride", "rider", "ridge", "rifle", "right", "rigid", "ring", "rinse", "riot", "ripe",
        "rise", "risen", "rises", "risk", "risky", "ritual", "rival", "river", "road", "roam",
        "roar", "roast", "robe", "robot", "robust", "rock", "rocket", "rocky", "role", "roll",
        "roller", "roman", "romance", "roof", "rookie", "root", "rope", "rose", "roses", "rotate",
        "rotor", "rough", "roughly", "round", "rounded", "route", "router", "routine", "royal", "rubber",
        "rubric", "ruby", "rude", "rugged", "ruin", "rule", "ruler", "rumor", "run", "runner",
        "running", "runtime", "runway", "rural", "rush", "rust", "rustic", "rustix", "rusty", "sacred",
        "saddle", "sadly", "safe", "safely", "safety", "saga", "sage", "said", "sail", "sailor",
        "saint", "sake", "salad", "salary", "sale", "salmon", "salon", "salt", "salty", "salute",
        "same", "sample", "sampler", "sand", "sandbox", "sandy", "sane", "sanity", "santa", "satire",
        "satisfy", "sauce", "sauna", "savage", "save", "saved", "saver", "saving", "savor", "saw",
        "say", "scalar", "scale", "scaled", "scaler", "scalp", "scan", "scandal", "scanner", "scar",
        "scarce", "scare", "scared", "scarf", "scatter", "scene", "scenic", "scent", "schema", "scheme",
        "scholar", "school", "science", "scissor", "scoop", "scope", "scoped", "score", "scored", "scorn",
        "scout", "scrap", "scrape", "scratch", "scream", "screen", "screw", "script", "scroll", "scrub",
        "seal", "sealed", "seam", "search", "season", "seat", "seated", "second", "secret", "section",
        "sector", "secure", "seed", "seek", "seeker", "seem", "seemed", "segment", "seize", "seldom",
        "select", "self", "sell", "seller", "semi", "senate", "send", "sender", "senior", "sense",
        "sensor", "sent", "sequel", "serde", "serial", "series", "serious", "sermon", "serve", "server",
        "service", "servo", "session", "set", "setter", "setting", "settle", "setup", "seven", "seventy",
        "several", "severe", "sew", "shade", "shaded", "shader", "shadow", "shaft", "shake", "shaken",
        "shall", "shallow", "shame", "shape", "shaped", "shard", "share", "shared", "shark", "sharp",
        "sharply", "shave", "shed", "sheep", "sheer", "sheet", "shelf", "shell", "shelter", "shield",
        "shift", "shifted", "shimmer", "shine", "shining", "shiny", "ship", "shirt", "shiver", "shock",
        "shoe", "shoot", "shop", "shore", "short", "shorter", "shortly", "shot", "should", "shout",
        "shove", "shovel", "show", "shower", "shown", "shred", "shrewd", "shriek", "shrimp", "shrine",
        "shrink", "shroud", "shrug", "shut", "shutter", "shuttle", "shy", "sibling", "sick", "side",
        "sidebar", "siege", "sift", "sigh", "sight", "sigma", "sign", "signal", "signed", "signer",
        "silence", "silent", "silicon", "silk", "silly", "silver", "similar", "simple", "simply", "since",
        "sincere", "sing", "singer", "single", "sink", "siren", "sister", "sit", "site", "sitter",
        "six", "sixteen", "sixth", "sixty", "size", "sized", "skate", "sketch", "skew", "ski",
        "skid", "skill", "skilled", "skim", "skin", "skinny", "skip", "skipped", "skirt", "skull",
        "sky", "slab", "slack", "slam", "slang", "slant", "slap", "slash", "slate", "slave",
        "slay", "sled", "sleek", "sleep", "sleepy", "sleeve", "slice", "sliced", "slick", "slide",
        "slider", "slight", "slim", "slime", "sling", "slip", "slit", "slogan", "slope", "slot",
        "slow", "slower", "slowly", "sludge", "slug", "slump", "small", "smaller", "smart", "smash",
        "smear", "smell", "smile", "smith", "smoke", "smoky", "smooth", "smudge", "snack", "snag",
        "snail", "snake", "snap", "snare", "snarl", "snatch", "sneak", "sneer", "sneeze", "sniff",
        "snippet", "snore", "snort", "snout", "snow", "snowy", "snug", "soak", "soap", "soar",
        "sober", "soccer", "social", "sock", "socket", "soda", "sodium", "sofa", "soft", "soften",
        "softly", "soil", "solar", "sold", "solder", "soldier", "sole", "solely", "solemn", "solid",
        "solo", "solve", "solved", "solver", "some", "somehow", "someone", "sonar", "song", "sonic",
        "soothe", "sore", "sorrow", "sorry", "sort", "sorted", "sorter", "sorts", "soul", "sound",
        "soup", "sour", "source", "south", "space", "spaced", "spacer", "spade", "span", "spare",
        "spark", "sparkle", "sparse", "spasm", "spawn", "speak", "speaker", "spear", "spec", "special",
        "species", "specify", "speck", "speech", "speed", "speedy", "spell", "spend", "spent", "sphere",
        "spice", "spicy", "spider", "spike", "spill", "spin", "spinal", "spindle", "spine", "spiral",
        "spirit", "spit", "spite", "splash", "spleen", "splice", "splint", "split", "spoil", "spoke",
        "spoken", "sponge", "sponsor", "spooky", "spool", "spoon", "sport", "spot", "spouse", "spout",
        "spray", "spread", "spree", "sprig", "spring", "sprint", "sprite", "sprout", "spruce", "spur",
        "spurn", "squad", "square", "squash", "squat", "squeak", "squeal", "squeeze", "squid", "squint",
        "squirm", "squirt", "stab", "stable", "stack", "stacked", "stadium", "staff", "stage", "staged",
        "stagger", "stain", "stair", "stake", "stale", "stalk", "stall", "stamp", "stance", "stand",
        "staple", "star", "starch", "stare", "stark", "starry", "start", "starter", "startup", "starve",
        "stash", "state", "stated", "static", "station", "stats", "statue", "status", "stay", "stead",
        "steady", "steak", "steal", "stealth", "steam", "steed", "steel", "steep", "steer", "stem",
        "stencil", "step", "stepper", "stereo", "stern", "stew", "stick", "sticker", "sticky", "stiff",
        "stifle", "stigma", "still", "stilt", "sting", "stingy", "stink", "stint", "stir", "stitch",
        "stock", "stocky", "stoic", "stoke", "stole", "stolen", "stomp", "stone", "stony", "stood",
        "stool", "stoop", "stop", "stopper", "storage", "store", "stored", "stork", "storm", "stormy",
        "story", "stout", "stove", "stow", "strace", "strain", "strait", "strand", "strange", "strap",
        "strata", "straw", "stray", "streak", "stream", "street", "stress", "stretch", "strew", "strict",
        "stride", "strife", "strike", "string", "strip", "stripe", "strive", "strobe", "strode", "stroke",
        "stroll", "strong", "strove", "struck", "struct", "strung", "strut", "stub", "stuck", "stud",
        "student", "studio", "study", "stuff", "stuffy", "stumble", "stump", "stun", "stung", "stunk",
        "stunt", "stupid", "sturdy", "style", "styled", "stylus", "suave", "sub", "subject", "sublime",
        "submit", "subnet", "subset", "subtle", "subtly", "suburb", "succeed", "success", "such", "suck",
        "suction", "sudden", "suffer", "suffice", "suffix", "sugar", "suggest", "suit", "suite", "suitor",
        "sulfur", "sulk", "sullen", "summary", "summer", "summit", "summon", "sun", "sunday", "sundry",
        "sunk", "sunken", "sunny", "sunrise", "sunset", "super", "superb", "supper", "supple", "supply",
        "support", "suppose", "supreme", "sure", "surely", "surf", "surface", "surge", "surgeon", "surgery",
        "surly", "surplus", "survey", "survive", "suspect", "suspend", "sustain", "swab", "swallow", "swamp",
        "swan", "swap", "swarm", "swat", "swatch", "sway", "swear", "sweat", "sweaty", "sweep",
        "sweet", "swell", "swept", "swerve", "swift", "swim", "swindle", "swine", "swing", "swipe",
        "swirl", "swish", "swiss", "switch", "swivel", "swoon", "swoop", "sword", "swore", "sworn",
        "swung", "symbol", "symlink", "symptom", "sync", "synced", "synonym", "syntax", "syrup", "system",
        "table", "tablet", "taboo", "tacit", "tack", "tackle", "tacky", "taco", "tact", "tactic",
        "tag", "tagged", "tail", "tailor", "taint", "take", "taken", "taker", "tale", "talent",
        "talk", "tall", "tally", "talon", "tame", "tamper", "tan", "tandem", "tang", "tanger",
        "tangle", "tango", "tangy", "tank", "tanker", "tanned", "taper", "tapir", "tardy", "target",
        "tariff", "tarmac", "tarot", "tarp", "tart", "task", "tassel", "taste", "tasty", "tatter",
        "tattle", "tattoo", "taught", "taunt", "taut", "tavern", "tax", "taxi", "teach", "teacher",
        "teak", "teal", "team", "tear", "tease", "tech", "tedious", "teeth", "telex", "tell",
        "teller", "temp", "temper", "temple", "tempo", "tempt", "tenant", "tend", "tender", "tenet",
        "tennis", "tenor", "tense", "tensor", "tent", "tenth", "tepid", "term", "terrace", "terrain",
        "terse", "test", "tested", "tester", "testing", "tether", "text", "texts", "texture", "thank",
        "thanks", "that", "thaw", "the", "theater", "theft", "their", "them", "theme", "then",
        "thence", "theory", "therapy", "there", "thermal", "these", "thesis", "thick", "thicken", "thief",
        "thigh", "thin", "thing", "think", "third", "thirst", "thirty", "this", "thistle", "thong",
        "thorn", "thorny", "those", "though", "thought", "thread", "threat", "three", "threw", "thrift",
        "thrill", "thrive", "throat", "throb", "throne", "throng", "through", "throw", "thrown", "thru",
        "thrush", "thrust", "thud", "thug", "thumb", "thump", "thunder", "thus", "thwart", "thyme",
        "tiara", "tibia", "tick", "ticker", "ticket", "tickle", "tidal", "tide", "tidy", "tier",
        "tiger", "tight", "tighten", "tightly", "tilde", "tile", "tiled", "till", "tilt", "timber",
        "time", "timed", "timely", "timeout", "timer", "timid", "timing", "tinder", "tinge", "tingle",
        "tinker", "tinkle", "tinsel", "tint", "tiny", "tip", "tipper", "tiptoe", "tirade", "tire",
        "tired", "tissue", "titan", "title", "titled", "toast", "toasty", "tobacco", "today", "toddle",
        "tofu", "toga", "toggle", "toil", "toilet", "token", "told", "toll", "tomato", "tomb",
        "tome", "tonal", "tone", "toned", "tongs", "tongue", "tonic", "tonight", "tonne", "tons",
        "tool", "toolbar", "toolkit", "toot", "tooth", "top", "topaz", "topic", "topple", "torch",
        "tore", "torment", "torn", "tornado", "torpedo", "torque", "torrent", "torso", "tort", "torture",
        "total", "totally", "tote", "totem", "touch", "touchy", "tough", "tour", "tourist", "tourn",
        "tout", "tow", "toward", "towel", "tower", "town", "toxic", "toxin", "toy", "trace",
        "traced", "tracer", "track", "tracker", "tract", "tractor", "trade", "trader", "traffic", "tragedy",
        "tragic", "trail", "trailer", "train", "trained", "trainer", "trait", "traitor", "tram", "tramp",
        "trample", "trance", "transit", "trap", "trash", "trauma", "travel", "tray", "tread", "treat",
        "treaty", "treble", "trek", "tremble", "tremor", "trench", "trend", "trendy", "trial", "tribe",
        "tribute", "trick", "trickle", "tricky", "tried", "trifle", "trigger", "trilogy", "trim", "trimmed",
        "trinity", "trinket", "trio", "trip", "triple", "triplet", "tripod", "trite", "triumph", "trivia",
        "trivial", "troll", "trolley", "troop", "trooper", "trophy", "tropic", "trot", "trouble", "trough",
        "trout", "trove", "trowel", "truce", "truck", "trudge", "true", "truly", "trump", "trumpet",
        "trunc", "trunk", "truss", "trust", "trusted", "trustee", "trusty", "truth", "try", "trying",
        "tryst", "tub", "tuba", "tube", "tubular", "tuck", "tuft", "tug", "tuition", "tulip",
        "tumble", "tumbler", "tummy", "tumor", "tumult", "tuna", "tundra", "tune", "tuned", "tuner",
        "tunic", "tunnel", "tuple", "turban", "turbine", "turbo", "turf", "turkey", "turmoil", "turn",
        "turned", "turnip", "turret", "turtle", "tusk", "tussle", "tutor", "tuxedo", "twang", "tweak",
        "tweed", "tweet", "twelve", "twenty", "twice", "twig", "twill", "twin", "twine", "twinge",
        "twinkle", "twirl", "twist", "twisted", "twit", "twitch", "two", "tycoon", "type", "typed",
        "typedef", "typeof", "typer", "types", "typhoon", "typical", "typing", "typo", "tyrant", "ubuntu",
        "udder", "ugly", "ulcer", "ultra", "umber", "umbra", "umpire", "unable", "unarmed", "unary",
        "unaware", "unborn", "unbox", "unboxed", "uncanny", "uncle", "unclear", "uncover", "under", "undergo",
        "undo", "undone", "undue", "unduly", "unearth", "uneasy", "uneven", "unfair", "unfit", "unfold",
        "unhappy", "unheard", "unholy", "unicode", "unify", "union", "unique", "unison", "unit", "unite",
        "united", "unity", "unix", "unjust", "unkind", "unknown", "unleash", "unless", "unlike", "unload",
        "unlock", "unlucky", "unmask", "unnamed", "unpack", "unpaid", "unplug", "unread", "unreal", "unrest",
        "unroll", "unsafe", "unseen", "unset", "unsure", "untamed", "untidy", "untie", "until", "untold",
        "untrue", "unused", "unusual", "unveil", "unwind", "unwise", "unwrap", "upbeat", "update", "updated",
        "upgrade", "upheld", "uphill", "uphold", "upkeep", "upland", "uplift", "upload", "upon", "upper",
        "upright", "uproar", "uproot", "upset", "upshot", "upside", "upstage", "upstart", "upstate", "uptake",
        "uptight", "uptown", "upturn", "upward", "uranium", "urban", "urchin", "urge", "urgency", "urgent",
        "usage", "use", "used", "useful", "useless", "user", "userid", "users", "uses", "usher",
        "using", "usual", "usually", "usurp", "utensil", "utf", "utility", "utilize", "utmost", "utopia",
        "utter", "utterly", "vacant", "vacate", "vaccine", "vacuum", "vague", "vaguely", "vain", "vale",
        "valet", "valid", "valley", "valor", "value", "valued", "values", "valve", "vampire", "van",
        "vandal", "vane", "vanilla", "vanish", "vanity", "vantage", "vapor", "var", "variant", "variety",
        "various", "varnish", "vars", "vary", "varying", "vase", "vast", "vastly", "vat", "vault",
        "vaunt", "vector", "veer", "vegan", "vehicle", "veil", "vein", "velcro", "velvet", "vendor",
        "veneer", "venom", "vent", "venture", "venue", "verb", "verbal", "verdict", "verge", "verify",
        "vermin", "versa", "verse", "version", "versus", "vertex", "vertigo", "very", "vessel", "vest",
        "vestige", "vet", "veteran", "veto", "vex", "via", "viable", "vial", "vibe", "vibrant",
        "vibrate", "vicar", "vice", "vicious", "victim", "victor", "victory", "video", "view", "viewer",
        "vigil", "vigor", "viking", "vile", "villa", "village", "villain", "vim", "vine", "vinegar",
        "vintage", "vinyl", "viola", "violate", "violent", "violet", "violin", "viper", "viral", "virgin",
        "virtual", "virtue", "virus", "visa", "visage", "viscera", "viscous", "vise", "visible", "visibly",
        "vision", "visit", "visitor", "visor", "vista", "visual", "vital", "vitamin", "vivid", "vividly",
        "vixen", "vocal", "vodka", "vogue", "voice", "voiced", "void", "volcano", "volley", "volt",
        "voltage", "volume", "vomit", "voodoo", "vortex", "vote", "voter", "voting", "vouch", "voucher",
        "vow", "vowel", "voyage", "vulgar", "vulture", "wad", "waddle", "wade", "wafer", "waffle",
        "waft", "wag", "wage", "wager", "wagon", "waif", "wail", "waist", "wait", "waiter",
        "waiting", "waive", "waiver", "wake", "waken", "waking", "walk", "walker", "walking", "walkway",
        "wall", "walled", "wallet", "wallop", "wallow", "walnut", "walrus", "waltz", "wand", "wander",
        "wane", "want", "wanted", "wanton", "war", "warble", "ward", "warden", "warder", "ware",
        "warfare", "warhead", "warily", "warlock", "warlord", "warm", "warmer", "warmly", "warmth", "warmup",
        "warn", "warning", "warp", "warped", "warrant", "warren", "warrior", "wart", "wary", "was",
        "wash", "washer", "washing", "wasp", "waste", "wasted", "watch", "watcher", "water", "watery",
        "watt", "wattage", "wave", "waved", "waver", "waving", "wavy", "wax", "waxen", "waxy",
        "way", "wayland", "ways", "wayside", "wayward", "weak", "weaken", "weaker", "weakly", "wealth",
        "wealthy", "wean", "weapon", "wear", "wearer", "wearing", "weary", "weasel", "weather", "weave",
        "weaver", "web", "webbing", "webcam", "weblog", "webpage", "website", "wed", "wedding", "wedge",
        "wedlock", "weed", "weedy", "week", "weekday", "weekend", "weekly", "weep", "weeping", "weevil",
        "weigh", "weight", "weighty", "weir", "weird", "weirdo", "welcome", "weld", "welder", "welfare",
        "well", "welling", "welt", "welter", "wench", "wend", "went", "wept", "were", "west",
        "western", "wet", "wetland", "whack", "whale", "whaler", "wharf", "what", "wheat", "wheedle",
        "wheel", "wheeled", "wheeler", "wheeze", "wheezy", "whelp", "when", "whence", "where", "whereas",
        "whereby", "wherein", "whereof", "whereon", "whereto", "whet", "whether", "whey", "which", "whiff",
        "while", "whilst", "whim", "whimper", "whimsy", "whine", "whiny", "whip", "whippet", "whir",
        "whirl", "whisk", "whisker", "whiskey", "whisky", "whisper", "whist", "whistle", "whit", "white",
        "whiten", "whiter", "whither", "whittle", "whiz", "who", "whoa", "whoever", "whole", "wholly",
        "whom", "whoop", "whopper", "whorl", "whose", "why", "wick", "wicked", "wicker", "wicket",
        "wide", "widely", "widen", "wider", "widest", "widget", "widow", "widower", "width", "wield",
        "wife", "wig", "wiggle", "wiggly", "wigwam", "wild", "wildcat", "wilder", "wildly", "wile",
        "will", "willful", "willing", "willow", "willowy", "wilt", "wily", "wimp", "wimpy", "win",
        "wince", "winch", "wind", "windbag", "winder", "winding", "window", "windy", "wine", "winery",
        "wing", "winged", "winger", "wink", "winner", "winning", "winnow", "wino", "winter", "wintry",
        "wipe", "wiper", "wire", "wired", "wiring", "wiry", "wisdom", "wise", "wisely", "wiser",
        "wish", "wishful", "wisp", "wispy", "wistful", "wit", "witch", "with", "within", "without",
        "witness", "witty", "wizard", "wobble", "wobbly", "woe", "woeful", "woke", "woken", "wolf",
        "wolfish", "woman", "womb", "wombat", "women", "won", "wonder", "wondrous", "wont", "woo",
        "wood", "wooded", "wooden", "woody", "woofer", "wool", "woolen", "woolly", "woozy", "word",
        "worded", "wording", "wordy", "wore", "work", "workday", "worked", "worker", "working", "workout",
        "world", "worldly", "worm", "wormy", "worn", "worried", "worry", "worse", "worsen", "worship",
        "worst", "worth", "worthy", "would", "wound", "wove", "woven", "wow", "wrack", "wraith",
        "wrangle", "wrap", "wrapped", "wrapper", "wrath", "wreak", "wreath", "wreathe", "wreck", "wren",
        "wrench", "wrest", "wrestle", "wretch", "wriggle", "wring", "wringer", "wrinkle", "wrinkly", "wrist",
        "writ", "write", "writer", "writhe", "writing", "written", "wrong", "wrongly", "wrote", "wrought",
        "wrung", "wry", "wryly", "xkb", "xml", "xor", "yacht", "yak", "yam", "yank",
        "yap", "yard", "yarn", "yaw", "yawn", "yea", "yeah", "year", "yearly", "yearn",
        "yeast", "yeasty", "yell", "yellow", "yelp", "yen", "yeoman", "yep", "yes", "yet",
        "yeti", "yew", "yield", "yodel", "yoga", "yogi", "yogurt", "yoke", "yokel", "yolk",
        "yonder", "you", "young", "younger", "your", "yours", "youth", "yowl", "yucca", "yuck",
        "yucky", "yule", "yummy", "yup", "yuppie", "zany", "zap", "zapper", "zeal", "zealot",
        "zealous", "zebra", "zen", "zenith", "zephyr", "zero", "zest", "zesty", "zeta", "zigzag",
        "zilch", "zinc", "zing", "zinger", "zip", "zipper", "zippy", "zircon", "zither", "zodiac",
        "zombie", "zonal", "zone", "zoned", "zoning", "zoo", "zoom", "zoomed", "zoon", "zucchini",
    ];

    assert!(corpus.len() >= 500, "corpus has {} words", corpus.len());

    let mut exact = 0usize;
    let mut mismatches = Vec::new();
    let mut exact_restore = 0usize;
    let mut mismatches_restore = Vec::new();
    for word in corpus {
        let input = format!("{word} ");
        let got = type_word(&input);
        if got == input {
            exact += 1;
        } else {
            mismatches.push((word, got));
        }

        let got_restore = type_word_with_restore(&input, true);
        if got_restore == input {
            exact_restore += 1;
        } else {
            mismatches_restore.push((word, got_restore));
        }
    }

    let pct = (exact as f64) * 100.0 / (corpus.len() as f64);
    let pct_restore = (exact_restore as f64) * 100.0 / (corpus.len() as f64);
    println!(
        "English corpus (restore=false): {exact}/{} ({pct:.2}%) exact; {} exceptions",
        corpus.len(),
        mismatches.len(),
    );
    println!(
        "English corpus (restore=true): {exact_restore}/{} ({pct_restore:.2}%) exact; {} exceptions: {:?}",
        corpus.len(),
        mismatches_restore.len(),
        mismatches_restore
    );
    assert!(
        pct >= 95.0,
        "English restoration accuracy (restore=false) {pct:.2}% < 95.0%; exceptions={mismatches:?}"
    );
    assert!(
        pct_restore >= 98.0,
        "English restoration accuracy (restore=true) {pct_restore:.2}% < 98.0%; exceptions={mismatches_restore:?}"
    );
    let ascii_losses_restore: Vec<&(&str, String)> = mismatches_restore
        .iter()
        .filter(|(word, got)| got.is_ascii() && got.trim_end() != *word)
        .collect();
    assert!(
        ascii_losses_restore.is_empty(),
        "restore=true must have 0 ASCII character losses in English corpus: {ascii_losses_restore:?}"
    );
}

#[test]
fn vietnamese_sentences_and_dictionary_zero_false_restore() {
    let sentences: &[(&str, &str)] = &[
        (
            "xin chaof cacs banj , toio laf nguoiwf vieetj nam . ",
            "xin chào các bạn , tôi là người việt nam . ",
        ),
        (
            "hoom nay troiwf ddepj quas , chungs ta ddi uoongs caf phee nhes ! ",
            "hôm nay trời đẹp quá , chúng ta đi uống cà phê nhé ! ",
        ),
        (
            "booj gox tieengs vieetj treen wayland phair nhanh vaf chinhs xacs . ",
            "bộ gõ tiếng việt trên wayland phải nhanh và chính xác . ",
        ),
        (
            "ngooi nhaf cuar oong baf owr been bowf soong hoongf . ",
            "ngôi nhà của ông bà ở bên bờ sông hồng . ",
        ),
        (
            "em gais toio hojc gioir toans vaf tieengs anh lawms . ",
            "em gái tôi học giỏi toán và tiếng anh lắm . ",
        ),
        (
            "muaf xuaan ddeens , hoa ddaof nowr rujwc rowx khawps phoos . ",
            "mùa xuân đến , hoa đào nở rực rỡ khắp phố . ",
        ),
        (
            "anh aays ddang chuyeenr duwx lieeuj tuwf mays chur sang mays khachs . ",
            "anh ấy đang chuyển dữ liệu từ máy chủ sang máy khách . ",
        ),
        (
            "chuowng trinhf nayf suwr dujng thuaatj toans timf kieems nhij phaan . ",
            "chương trình này sử dụng thuật toán tìm kiếm nhị phân . ",
        ),
        (
            "toaf nhaf cao taangf nawmf giuwax trung taam thanhf phoos . ",
            "toà nhà cao tầng nằm giữa trung tâm thành phố . ",
        ),
        (
            "banj cos theer ddojc cacs quyeenr sachs hay veef lichj suwr . ",
            "bạn có thể đọc các quyển sách hay về lịch sử . ",
        ),
        (
            "khuya rooif maf ngoaif dduowngf vaaxn cofn tieengs xe buyts chajy . ",
            "khuya rồi mà ngoài đường vẫn còn tiếng xe buýt chạy . ",
        ),
        (
            "cajnh giuowngf ngur cos mootj chieecs ghees goox cux . ",
            "cạnh giường ngủ có một chiếc ghế gỗ cũ . ",
        ),
        (
            "nhuwngx ngoawnf ngoeof cuar con dduowngf mieenf nuis . ",
            "những ngoằn ngoèo của con đường miền núi . ",
        ),
        (
            "banj thuys lamf vieecj owr uyr ban nhaan daan tinhr . ",
            "bạn thuý làm việc ở uỷ ban nhân dân tỉnh . ",
        ),
        (
            "hoa hoef nowr ddaayf vuownf vaf huowng thowm ngaof ngatj . ",
            "hoa hoè nở đầy vườn và hương thơm ngào ngạt . ",
        ),
        (
            "chungs ta caanf giuwx gifn vawn hoas truyeenf thoongs daan toocj . ",
            "chúng ta cần giữ gìn văn hoá truyền thống dân tộc . ",
        ),
        (
            "con huouw cao coor ddang awn las treen caay cao . ",
            "con hươu cao cổ đang ăn lá trên cây cao . ",
        ),
        (
            "toio muoons thuwr mootj bats phowr bof nongs hooir . ",
            "tôi muốn thử một bát phở bò nóng hổi . ",
        ),
        (
            "nhuwng giups cho vieecj troojm xoay khuaanr huaans hueej muoongx ngay phaanf kieemr tra suwar xuoongs dongf . ",
            "nhưng giúp cho việc trộm xoay khuẩn huấn huệ muỗng ngay phần kiểm tra sửa xuống dòng . ",
        ),
    ];

    let bug2_words = [
        ("nhungw", "nhưng"),
        ("nhuwng", "nhưng"),
        ("nhuwngs", "nhứng"),
        ("chuwng", "chưng"),
        ("huwng", "hưng"),
        ("duwng", "dưng"),
        ("buwngs", "bứng"),
        ("dduwng", "đưng"),
        ("khuwng", "khưng"),
        ("giups", "giúp"),
        ("giumf", "giùm"),
        ("gianx", "giãn"),
        ("giaamx", "giẫm"),
        ("giaays", "giấy"),
        ("giaaus", "giấu"),
        ("giaatj", "giật"),
        ("giaanj", "giận"),
        ("gieeux", "giễu"),
        ("troojm", "trộm"),
        ("xoay", "xoay"),
        ("khuaanr", "khuẩn"),
        ("huaans", "huấn"),
        ("hueej", "huệ"),
        ("muoongx", "muỗng"),
        ("uowm", "ươm"),
        ("uowms", "ướm"),
        ("uown", "ươn"),
        ("uowns", "ướn"),
        ("uownj", "ượn"),
        ("ngay", "ngay"),
        ("ngayf", "ngày"),
        ("queex", "quễ"),
        ("gienges", "giếng"),
        ("gieengs", "giếng"),
        ("pooong", "poong"),
    ];
    for (keys, expected) in bug2_words {
        assert_eq!(
            type_word(&format!("{keys} ")),
            format!("{expected} "),
            "Bug #2 word failed for keys={keys:?}"
        );
    }

    let mut total_vi_syllables = 0usize;
    for (idx, (keys, expected)) in sentences.iter().enumerate() {
        let mut engine = TelexEngine::new(MacroTable::new());
        let (got, _) = simulate_type(&mut engine, keys);
        assert_eq!(got, *expected, "sentence #{idx} failed");
        total_vi_syllables += expected
            .split_whitespace()
            .filter(|w| w.chars().all(|c| c.is_alphabetic()) && *w != "wayland")
            .count();
    }
    assert!(
        total_vi_syllables >= 150,
        "tested {total_vi_syllables} Vietnamese syllables in sentences"
    );

    let count = syllable_count();
    assert!((6000..=18000).contains(&count), "syllable count={count}");

    let raw_dict = include_str!("../data/vi_syllables.txt");
    let all_words: Vec<&str> = raw_dict.lines().filter(|l| !l.is_empty()).collect();
    assert_eq!(all_words.len(), count);
    assert!(all_words.windows(2).all(|w| w[0] < w[1]));

    let mut rejected_prefix = Vec::new();
    let mut mismatched_tone = Vec::new();
    for word in &all_words {
        assert!(is_valid_syllable(word), "dict word rejected: {word}");
        if !is_valid_vi_prefix(word) {
            rejected_prefix.push(*word);
        }
        let upper = word.to_uppercase();
        assert!(is_valid_syllable(&upper), "upper dict word rejected: {upper}");

        let letters: Vec<Letter> = word
            .chars()
            .map(|ch| {
                if ch == 'đ' || ch == 'Đ' {
                    Letter::d_stroke(ch == 'Đ')
                } else if let Some((base, shape, tone, u)) = decompose_vowel(ch) {
                    Letter::vowel(base, shape, tone, u)
                } else {
                    Letter::consonant(ch.to_ascii_lowercase(), ch.is_uppercase())
                }
            })
            .collect();
        let toned_positions: Vec<usize> = letters
            .iter()
            .enumerate()
            .filter_map(|(idx, l)| match l.kind {
                wayland_vinput::engine::vowel::LetterKind::Vowel { tone, .. }
                    if tone != Tone::None =>
                {
                    Some(idx)
                }
                _ => None,
            })
            .collect();
        if !toned_positions.is_empty() {
            if toned_positions.len() != 1 || find_tone_target(&letters) != Some(toned_positions[0])
            {
                mismatched_tone.push(*word);
            }
        }
    }
    assert!(
        rejected_prefix.is_empty(),
        "dict words rejected by is_valid_vi_prefix ({}): {:?}",
        rejected_prefix.len(),
        &rejected_prefix[..rejected_prefix.len().min(60)]
    );
    assert!(
        mismatched_tone.is_empty(),
        "dict words with tone index mismatch vs find_tone_target ({}): {:?}",
        mismatched_tone.len(),
        &mismatched_tone[..mismatched_tone.len().min(60)]
    );
}

#[test]
fn undo_stack_restores_previous_word_for_tone_edit() {
    let mut engine = TelexEngine::new(MacroTable::new());
    let (mut screen, _) = simulate_type(&mut engine, "xin chao ");
    assert_eq!(screen, "xin chao ");

    let outcome = simulate_backspace(&mut engine, &mut screen);
    assert_eq!(outcome, BackspaceOutcome::RestoredPreviousWord);
    assert_eq!(screen, "xin chao");
    assert!(engine.is_composing());
    assert_eq!(engine.current_text(), "chao");

    let diff_f = engine.feed_char('f');
    apply_diff(&mut screen, &diff_f);
    assert_eq!(screen, "xin chào");
    assert_eq!(diff_f.backspaces, 2);
    assert_eq!(diff_f.text, "ào");

    let diff_sp = engine.feed_boundary(' ');
    apply_diff(&mut screen, &diff_sp);
    assert_eq!(screen, "xin chào ");
}

#[test]
fn undo_stack_evicts_oldest_word_past_max_depth() {
    let mut engine = TelexEngine::new(MacroTable::new());
    let words = [
        "mot", "hai", "ba", "bon", "nam", "sau", "bay", "tam", "chin", "muoi", "mot", "hai", "ba",
    ];
    let sentence = format!("{} ", words.join(" "));
    let (mut screen, _) = simulate_type(&mut engine, &sentence);
    assert_eq!(screen, sentence);

    for expected_word in words[1..].iter().rev() {
        assert_eq!(
            simulate_backspace(&mut engine, &mut screen),
            BackspaceOutcome::RestoredPreviousWord
        );
        assert_eq!(engine.current_text(), *expected_word);
        for _ in 0..expected_word.chars().count() {
            simulate_backspace(&mut engine, &mut screen);
        }
        assert!(!engine.is_composing());
    }
    assert_eq!(
        simulate_backspace(&mut engine, &mut screen),
        BackspaceOutcome::PassThrough
    );
    assert!(!engine.is_composing());
}

#[test]
fn backspace_restores_word_across_punctuation_and_double_space() {
    for (initial, seps, append, expected) in [
        ("chao, ", 2usize, "f", "chào"),
        ("ban. ", 2, "j", "bạn"),
        ("(chao) ", 2, "f", "(chào"),
        ("chao  ", 2, "f", "chào"),
    ] {
        let mut engine = TelexEngine::new(MacroTable::new());
        let (mut screen, _) = simulate_type(&mut engine, initial);
        assert_eq!(screen, initial);

        for idx in 0..seps {
            let outcome = simulate_backspace(&mut engine, &mut screen);
            let expected_outcome = if idx + 1 == seps {
                BackspaceOutcome::RestoredPreviousWord
            } else {
                BackspaceOutcome::PassThrough
            };
            assert_eq!(outcome, expected_outcome, "initial={initial} step={idx}");
        }
        for ch in append.chars() {
            let diff = engine.feed_char(ch);
            apply_diff(&mut screen, &diff);
        }
        assert_eq!(screen, expected, "initial={initial}");
    }
}

#[test]
fn flush_clears_active_buffer_and_undo_stack() {
    let mut engine = TelexEngine::new(MacroTable::new());
    let (mut screen, _) = simulate_type(&mut engine, "xin chao ");
    engine.flush();
    assert!(!engine.is_composing());
    assert_eq!(
        simulate_backspace(&mut engine, &mut screen),
        BackspaceOutcome::PassThrough
    );
    assert!(!engine.is_composing());
}

#[test]
fn backspace_repositions_tone_and_stays_in_sync() {
    let mut engine = TelexEngine::new(MacroTable::new());
    let (mut screen, _) = simulate_type(&mut engine, "hoaf");
    assert_eq!(screen, "hoà");

    let out = simulate_backspace(&mut engine, &mut screen);
    assert_eq!(
        out,
        BackspaceOutcome::EmitDiff(TextDiff {
            backspaces: 2,
            text: "ò".to_string(),
        })
    );
    assert_eq!(screen, "hò");

    let mut engine = TelexEngine::new(MacroTable::new());
    let (mut screen, _) = simulate_type(&mut engine, "tuongwr");
    assert_eq!(screen, "tưởng");
    assert_eq!(
        simulate_backspace(&mut engine, &mut screen),
        BackspaceOutcome::PassThrough
    );
    assert_eq!(screen, "tưởn");
    assert_eq!(
        simulate_backspace(&mut engine, &mut screen),
        BackspaceOutcome::PassThrough
    );
    assert_eq!(screen, "tưở");
    assert_eq!(
        simulate_backspace(&mut engine, &mut screen),
        BackspaceOutcome::EmitDiff(TextDiff {
            backspaces: 2,
            text: "ử".to_string(),
        })
    );
    assert_eq!(screen, "tử");
}

#[test]
fn uo_horn_shape_replacement_and_stop_coda_tone_correction() {
    let uo_and_boundary_cases = [
        ("thuowr", "thuở"),
        ("thuorw", "thuở"),
        ("huow", "huơ"),
        ("khuow", "khuơ"),
        ("quow", "quơ"),
        ("thuowng", "thương"),
        ("tuowngr", "tưởng"),
        ("nguowif", "người"),
        ("huowu", "hươu"),
        ("dduowcj", "được"),
        ("muownj", "mượn"),
        ("uowwk", "uowk"),
    ];
    for (keys, expected) in uo_and_boundary_cases {
        assert_eq!(type_word(keys), expected, "mid-word keys={keys:?}");
        assert_eq!(
            type_word(&format!("{keys} ")),
            format!("{expected} "),
            "boundary keys={keys:?}"
        );
    }
    assert_eq!(type_word("two "), "two ");

    let mut step_engine = TelexEngine::new(MacroTable::new());
    let mut step_screen = String::new();
    let tuwongr_steps = [
        ('t', 0usize, "t", "t"),
        ('u', 0, "u", "tu"),
        ('w', 1, "ư", "tư"),
        ('o', 1, "uơ", "tuơ"),
        ('n', 2, "ươn", "tươn"),
        ('g', 0, "g", "tương"),
        ('r', 3, "ởng", "tưởng"),
    ];
    for (ch, expected_bs, expected_text, expected_screen) in tuwongr_steps {
        let diff = step_engine.feed_char(ch);
        assert_eq!(
            diff,
            TextDiff {
                backspaces: expected_bs,
                text: expected_text.to_string(),
            },
            "tuwongr step diff mismatch at {ch:?}"
        );
        apply_diff(&mut step_screen, &diff);
        assert_eq!(step_screen, expected_screen);
    }

    let mut bs_engine = TelexEngine::new(MacroTable::new());
    let (mut bs_screen, _) = simulate_type(&mut bs_engine, "thuowng");
    assert_eq!(bs_screen, "thương");
    for expected in ["thươn", "thươ", "thư"] {
        assert_eq!(
            simulate_backspace(&mut bs_engine, &mut bs_screen),
            BackspaceOutcome::PassThrough
        );
        assert_eq!(bs_screen, expected);
    }

    let shape_replacement_mid = [
        ("towo", "tô"),
        ("toow", "tơ"),
        ("caaw", "că"),
        ("cawa", "câ"),
        ("muownos", "muốn"),
        ("muoonw", "mươn"),
        ("muoown", "mươn"),
        ("tooiw", "tơi"),
    ];
    for (keys, expected) in shape_replacement_mid {
        assert_eq!(type_word(keys), expected, "shape replacement keys={keys:?}");
    }
    let shape_replacement_boundary = [
        ("towo ", "tô "),
        ("toow ", "tơ "),
        ("caawn ", "căn "),
        ("cawan ", "cân "),
        ("muownos ", "muốn "),
        ("muoonw ", "mươn "),
        ("muoown ", "mươn "),
        ("tooiw ", "tơi "),
    ];
    for (keys, expected) in shape_replacement_boundary {
        assert_eq!(type_word(keys), expected, "shape boundary keys={keys:?}");
    }

    let shape_english_safe = ["away", "awake", "award", "aware", "await", "wood", "wow"];
    for word in shape_english_safe {
        let input = format!("{word} ");
        assert_eq!(type_word(&input), input, "English safety failed for {word:?}");
        assert_eq!(
            type_word_with_restore(&input, true),
            input,
            "English safety (restore=true) failed for {word:?}"
        );
    }

    let stop_coda_correction_cases = [
        ("vieetfs", "viết"),
        ("vieetfj", "việt"),
        ("batfs", "bát"),
        ("bacfs", "bác"),
        ("bapfs", "báp"),
        ("bachfs", "bách"),
    ];
    for (keys, expected) in stop_coda_correction_cases {
        assert_eq!(type_word(keys), expected, "stop-coda mid keys={keys:?}");
        assert_eq!(
            type_word(&format!("{keys} ")),
            format!("{expected} "),
            "stop-coda boundary keys={keys:?}"
        );
    }
    assert_eq!(type_word("batfz"), "bat");
    assert_eq!(type_word("batfzs "), "bát ");
    assert_eq!(type_word("batf "), "batf ");
    assert_eq!(type_word("batff "), "batf ");

    let stop_coda_english_safe = [
        "carts", "darts", "sorts", "parts", "hurts", "marts", "tarts", "catfish", "hotfix",
        "matrix", "petrol", "metres",
    ];
    for word in stop_coda_english_safe {
        let input = format!("{word} ");
        assert_eq!(
            type_word(&input),
            input,
            "stop-coda English safety failed for {word:?}"
        );
        assert_eq!(
            type_word_with_restore(&input, true),
            input,
            "stop-coda English safety (restore=true) failed for {word:?}"
        );
    }
}

struct TelexParts {
    has_d_stroke: bool,
    base: Vec<char>,
    shapes: Vec<(usize, char)>,
    literal_oo_second: Option<usize>,
    tone: Option<char>,
    first_vowel_idx: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TelexOrder {
    Immediate,
    MarksAtEnd,
    DLast,
    DAfterFirstVowel,
    ToneBeforeShape,
    ToneAfterFirstVowel,
}

fn tone_to_telex(tone: Tone) -> Option<char> {
    match tone {
        Tone::None => None,
        Tone::Sac => Some('s'),
        Tone::Huyen => Some('f'),
        Tone::Hoi => Some('r'),
        Tone::Nga => Some('x'),
        Tone::Nang => Some('j'),
    }
}

fn parse_telex_parts(word: &str) -> TelexParts {
    let mut has_d_stroke = false;
    let mut base = Vec::new();
    let mut shapes: Vec<(usize, char)> = Vec::new();
    let mut literal_oo_second = None;
    let mut tone_key = None;
    let mut first_vowel_idx = None;
    let mut prev_vowel: Option<(BaseVowel, VowelShape)> = None;

    for (idx, ch) in word.chars().enumerate() {
        if ch == 'đ' {
            has_d_stroke = true;
            base.push('d');
            prev_vowel = None;
        } else if let Some((bv, shape, tone, _)) = decompose_vowel(ch) {
            base.push(bv.as_ascii());
            if first_vowel_idx.is_none() {
                first_vowel_idx = Some(idx);
            }
            if let Some(t) = tone_to_telex(tone) {
                tone_key = Some(t);
            }
            if prev_vowel == Some((BaseVowel::O, VowelShape::Plain))
                && bv == BaseVowel::O
                && shape == VowelShape::Plain
            {
                literal_oo_second = Some(idx);
            }
            if prev_vowel == Some((BaseVowel::U, VowelShape::Horn))
                && bv == BaseVowel::O
                && shape == VowelShape::Horn
            {
                if let Some(last) = shapes.last_mut() {
                    *last = (idx, 'w');
                }
            } else {
                match shape {
                    VowelShape::Plain => {}
                    VowelShape::Circumflex => shapes.push((idx, bv.as_ascii())),
                    VowelShape::Breve | VowelShape::Horn => shapes.push((idx, 'w')),
                }
            }
            prev_vowel = Some((bv, shape));
        } else {
            base.push(ch);
            prev_vowel = None;
        }
    }

    TelexParts {
        has_d_stroke,
        base,
        shapes,
        literal_oo_second,
        tone: tone_key,
        first_vowel_idx: first_vowel_idx.expect("dictionary syllable must contain a vowel"),
    }
}

fn shape_mark_at(parts: &TelexParts, idx: usize) -> Option<char> {
    parts
        .shapes
        .iter()
        .find_map(|&(pos, mark)| (pos == idx).then_some(mark))
}

fn encode_telex_order(parts: &TelexParts, order: TelexOrder) -> String {
    let mut out = String::with_capacity(parts.base.len() + 4);
    let inline_d_pos = match order {
        TelexOrder::DLast => None,
        TelexOrder::DAfterFirstVowel => Some(parts.first_vowel_idx),
        _ => Some(0),
    };
    let inline_shapes = matches!(
        order,
        TelexOrder::Immediate | TelexOrder::DAfterFirstVowel | TelexOrder::ToneAfterFirstVowel
    );
    let inline_tone = order == TelexOrder::ToneAfterFirstVowel;

    for (i, &ch) in parts.base.iter().enumerate() {
        out.push(ch);
        if parts.literal_oo_second == Some(i) {
            out.push('o');
        }
        if inline_d_pos == Some(i) && parts.has_d_stroke {
            out.push('d');
        }
        if inline_tone
            && i == parts.first_vowel_idx
            && let Some(t) = parts.tone
        {
            out.push(t);
        }
        if inline_shapes && let Some(mark) = shape_mark_at(parts, i) {
            out.push(mark);
        }
    }

    if order == TelexOrder::ToneBeforeShape
        && let Some(t) = parts.tone
    {
        out.push(t);
    }
    if !inline_shapes {
        for &(_, mark) in &parts.shapes {
            out.push(mark);
        }
    }
    if !inline_tone
        && order != TelexOrder::ToneBeforeShape
        && let Some(t) = parts.tone
    {
        out.push(t);
    }
    if order == TelexOrder::DLast && parts.has_d_stroke {
        out.push('d');
    }
    out
}

#[test]
fn all_dictionary_syllables_pass_six_telex_orders() {
    let raw_dict = include_str!("../data/vi_syllables.txt");
    let all_words: Vec<&str> = raw_dict.lines().filter(|l| !l.is_empty()).collect();
    assert_eq!(all_words.len(), syllable_count());

    let uo_undo_midword_cases = [
        ("huowrr", "huơr", "huowrr "),
        ("thuowrr", "thuơr", "thuowrr "),
        ("duowdd", "duơd", "duowdd "),
        ("huowszz", "huơz", "huowsz "),
    ];
    for (keys, expected_midword, expected_committed) in uo_undo_midword_cases {
        assert_eq!(
            type_word(keys),
            expected_midword,
            "uơ undo mid-word must not promote u->ư for {keys:?}"
        );
        assert_eq!(
            type_word(&format!("{keys} ")),
            expected_committed,
            "uơ undo committed mismatch for {keys:?}"
        );
    }

    let orders = [
        TelexOrder::Immediate,
        TelexOrder::MarksAtEnd,
        TelexOrder::DLast,
        TelexOrder::DAfterFirstVowel,
        TelexOrder::ToneBeforeShape,
        TelexOrder::ToneAfterFirstVowel,
    ];

    let mut engine = TelexEngine::new(MacroTable::new());
    let mut tested = 0usize;
    let mut failures = Vec::new();

    for word in &all_words {
        let parts = parse_telex_parts(word);
        let expected = format!("{word} ");
        for order in orders {
            if word.ends_with('k')
                && matches!(
                    order,
                    TelexOrder::MarksAtEnd | TelexOrder::DLast | TelexOrder::ToneBeforeShape
                )
            {
                tested += 1;
                continue;
            }
            engine.flush();
            let keys = encode_telex_order(&parts, order);
            let input = format!("{keys} ");
            let (got, _) = simulate_type(&mut engine, &input);
            tested += 1;
            if got != expected && failures.len() < 40 {
                failures.push((word.to_string(), order, keys, got));
            }
        }
    }

    assert_eq!(tested, all_words.len() * orders.len());
    assert!(
        failures.is_empty(),
        "Telex 6-order dictionary failures ({} shown): {failures:?}",
        failures.len()
    );
}

#[test]
fn macro_expansion_case_preservation_and_undo_sync() {
    let mut macros = MacroTable::new();
    macros.insert("ko", "không");
    macros.insert("dc", "được");

    let cases = [
        ("ko ", "không "),
        ("Ko ", "Không "),
        ("KO ", "KHÔNG "),
        ("dc ", "được "),
        ("Dc ", "Được "),
        ("DC ", "ĐƯỢC "),
    ];
    for (input, expected) in cases {
        let mut engine = TelexEngine::new(macros.clone());
        let (got, _) = simulate_type(&mut engine, input);
        assert_eq!(got, expected, "macro input={input:?}");
    }

    let mut engine = TelexEngine::new(macros);
    let (mut screen, _) = simulate_type(&mut engine, "ko ");
    assert_eq!(screen, "không ");
    assert_eq!(
        simulate_backspace(&mut engine, &mut screen),
        BackspaceOutcome::RestoredPreviousWord
    );
    assert_eq!(screen, "không");
    assert_eq!(engine.current_text(), "không");
    simulate_backspace(&mut engine, &mut screen);
    assert_eq!(screen, "khôn");
    assert_eq!(engine.current_text(), "khôn");
}

#[test]
fn p22_toned_macro_backspace_raw_sync_stop_coda_and_syllables() {
    let mut macros = MacroTable::new();
    macros.insert("dc", "được");
    macros.insert("vn", "Việt Nam");
    macros.insert("vnd", "100₫");
    macros.insert("cn", "你好");

    let mut dc_engine = TelexEngine::new(macros.clone());
    let (mut dc_screen, _) = simulate_type(&mut dc_engine, "dc ");
    assert_eq!(dc_screen, "được ");
    assert_eq!(
        simulate_backspace(&mut dc_engine, &mut dc_screen),
        BackspaceOutcome::RestoredPreviousWord
    );
    assert_eq!(dc_screen, "được");
    assert_eq!(
        simulate_backspace(&mut dc_engine, &mut dc_screen),
        BackspaceOutcome::PassThrough
    );
    assert_eq!(dc_screen, "đượ");
    let diff = dc_engine.feed_char('c');
    apply_diff(&mut dc_screen, &diff);
    let diff = dc_engine.feed_boundary(' ');
    apply_diff(&mut dc_screen, &diff);
    assert_eq!(dc_screen, "được ");

    let mut vn_engine = TelexEngine::new(macros.clone());
    let (mut vn_screen, _) = simulate_type(&mut vn_engine, "vn ");
    assert_eq!(vn_screen, "Việt Nam ");
    assert_eq!(
        simulate_backspace(&mut vn_engine, &mut vn_screen),
        BackspaceOutcome::RestoredPreviousWord
    );
    assert_eq!(vn_screen, "Việt Nam");
    assert_eq!(
        simulate_backspace(&mut vn_engine, &mut vn_screen),
        BackspaceOutcome::PassThrough
    );
    assert_eq!(vn_screen, "Việt Na");
    for expected in ["Việt N", "Việt ", "Việt", "Việ"] {
        assert_eq!(
            simulate_backspace(&mut vn_engine, &mut vn_screen),
            BackspaceOutcome::PassThrough
        );
        assert_eq!(vn_screen, expected);
    }

    for (trigger, expanded, after_bs) in [("vnd ", "100₫ ", "100"), ("cn ", "你好 ", "你")] {
        let mut m_engine = TelexEngine::new(macros.clone());
        let (mut m_screen, _) = simulate_type(&mut m_engine, trigger);
        assert_eq!(m_screen, expanded);
        assert_eq!(
            simulate_backspace(&mut m_engine, &mut m_screen),
            BackspaceOutcome::RestoredPreviousWord
        );
        assert_eq!(
            simulate_backspace(&mut m_engine, &mut m_screen),
            BackspaceOutcome::PassThrough
        );
        assert_eq!(m_screen, after_bs);
    }

    let backspace_sequences: &[(&str, &str)] = &[
        ("viee\x08sit ", "visit "),
        ("cas\x08ome ", "come "),
        ("taaa\x08\x08aan ", "tân "),
        ("ass\x08s ", "á "),
        ("toon\x08o ", "too "),
    ];
    for &(seq, expected) in backspace_sequences {
        let mut engine = TelexEngine::new(MacroTable::new());
        let mut screen = String::new();
        for ch in seq.chars() {
            if ch == '\x08' {
                let _ = simulate_backspace(&mut engine, &mut screen);
            } else {
                let diff = if ch.is_ascii_alphabetic() {
                    engine.feed_char(ch)
                } else {
                    engine.feed_boundary(ch)
                };
                apply_diff(&mut screen, &diff);
            }
        }
        assert_eq!(screen, expected, "backspace sequence {seq:?}");
    }

    let free_stop_coda_cases = [
        ("batfs ", "bát "),
        ("bafcs ", "bác "),
        ("bafps ", "báp "),
        ("bafchs ", "bách "),
        ("vietfej ", "việt "),
        ("dduocfwj ", "được "),
        ("bacfhs ", "bách "),
        ("baft ", "baft "),
        ("gifts ", "gifts "),
        ("lifts ", "lifts "),
        ("lefts ", "lefts "),
        ("thefts ", "thefts "),
        ("softs ", "softs "),
        ("lofts ", "lofts "),
        ("rafts ", "rafts "),
        ("carts ", "carts "),
        ("sorts ", "sorts "),
        ("hurts ", "hurts "),
        ("catfish ", "catfish "),
        ("metres ", "metres "),
    ];
    for (input, expected) in free_stop_coda_cases {
        assert_eq!(type_word(input), expected, "stop-coda case {input:?}");
    }

    let syllable_cases = [
        ("thuwor ", "thuở "),
        ("twongo ", "tuông "),
        ("quyuj ", "quỵu "),
        ("was ", "ứa "),
        ("won ", "ươn "),
        ("wi-fi ", "wi-fi "),
    ];
    for (input, expected) in syllable_cases {
        assert_eq!(type_word(input), expected, "syllable case {input:?}");
    }
}

#[test]
fn p23_telex_deactivate_restores_invalid_intermediate_only() {
    let mut macros = MacroTable::new();
    macros.insert("ko", "không");
    let mut engine = TelexEngine::new(macros);

    assert_eq!(engine.deactivate(), TextDiff::empty());

    let (mut screen, _) = simulate_type(&mut engine, "use");
    assert_eq!(screen, "ué");
    assert!(engine.is_composing());
    let diff = engine.deactivate();
    assert_eq!(
        diff,
        TextDiff {
            backspaces: 1,
            text: "se".to_string(),
        }
    );
    apply_diff(&mut screen, &diff);
    assert_eq!(screen, "use");
    assert!(!engine.is_composing());

    let (mut valid_screen, _) = simulate_type(&mut engine, "tuongwr");
    assert_eq!(valid_screen, "tưởng");
    assert_eq!(engine.deactivate(), TextDiff::empty());
    assert_eq!(valid_screen, "tưởng");
    assert!(!engine.is_composing());
    assert_eq!(
        simulate_backspace(&mut engine, &mut valid_screen),
        BackspaceOutcome::PassThrough
    );

    let (macro_screen, _) = simulate_type(&mut engine, "ko");
    assert_eq!(macro_screen, "ko");
    assert_eq!(engine.deactivate(), TextDiff::empty());
    assert!(!engine.is_composing());

    let (undo_screen, _) = simulate_type(&mut engine, "ass");
    assert_eq!(undo_screen, "as");
    assert_eq!(engine.deactivate(), TextDiff::empty());
    assert!(!engine.is_composing());
}

#[test]
fn p29_audit_f01_f02_f03_f04_f05_f07_f08_fixes() {
    let f01_sentence = "tooi muoons dduwowcj nguwowif khacs hieeur vaf thuwowng ";
    assert_eq!(
        type_word(f01_sentence),
        "tôi muốn được người khác hiểu và thương "
    );
    assert_eq!(type_word("bwowcs "), "bước ");
    assert_eq!(type_word("twowngr "), "tưởng ");
    assert_eq!(type_word("thuwowr "), "thuở ");
    assert_eq!(type_word("wow "), "wow ");

    let mut uo_count = 0usize;
    let mut uwow_failures = Vec::new();
    let mut bwow_failures = Vec::new();
    let raw_dict = include_str!("../data/vi_syllables.txt");
    for word in raw_dict.lines().filter(|l| !l.is_empty()) {
        let chars: Vec<char> = word.chars().collect();
        let mut uo_pos = None;
        for i in 0..chars.len().saturating_sub(1) {
            let left = decompose_vowel(chars[i]);
            let right = decompose_vowel(chars[i + 1]);
            if matches!(left, Some((BaseVowel::U, VowelShape::Horn, _, _)))
                && matches!(right, Some((BaseVowel::O, VowelShape::Horn, _, _)))
            {
                uo_pos = Some(i);
                break;
            }
        }
        let Some(u_idx) = uo_pos else {
            continue;
        };
        uo_count += 1;
        let parts = parse_telex_parts(word);
        let mut uwow_seq = String::new();
        if parts.has_d_stroke {
            uwow_seq.push_str("dd");
        }
        for (idx, &b) in parts.base.iter().enumerate() {
            if idx == 0 && parts.has_d_stroke {
                continue;
            }
            uwow_seq.push(b);
            if idx == u_idx || idx == u_idx + 1 {
                uwow_seq.push('w');
            }
        }
        if let Some(t) = parts.tone {
            uwow_seq.push(t);
        }
        uwow_seq.push(' ');
        let got_uwow = type_word(&uwow_seq);
        if got_uwow != format!("{word} ") {
            uwow_failures.push((word, uwow_seq, got_uwow));
        }

        if u_idx > 0 {
            let mut bwow_seq = String::new();
            if parts.has_d_stroke {
                bwow_seq.push_str("dd");
            }
            for (idx, &b) in parts.base.iter().enumerate() {
                if idx == 0 && parts.has_d_stroke {
                    continue;
                }
                if idx == u_idx {
                    bwow_seq.push('w');
                } else {
                    bwow_seq.push(b);
                    if idx == u_idx + 1 {
                        bwow_seq.push('w');
                    }
                }
            }
            if let Some(t) = parts.tone {
                bwow_seq.push(t);
            }
            bwow_seq.push(' ');
            let got_bwow = type_word(&bwow_seq);
            if got_bwow != format!("{word} ") {
                bwow_failures.push((word, bwow_seq, got_bwow));
            }
        }
    }
    assert!(uo_count >= 812, "expected >= 812 ươ syllables, got {uo_count}");
    assert!(uwow_failures.is_empty(), "F01 uwow failures: {uwow_failures:?}");
    assert!(bwow_failures.is_empty(), "F01 bwow failures: {bwow_failures:?}");

    let f02_cases = [
        ("luoopj thuoopj ", "luộp thuộp "),
        ("ngoawpj ", "ngoặp "),
        ("lem nhoemf ", "lem nhoèm "),
        ("xoenhf xoangf ", "xoènh xoàng "),
        ("nhai nhoeps ", "nhai nhoép "),
        ("toecs ", "toéc "),
        ("rachs roetj ", "rách roẹt "),
        ("banhs pias ", "bánh pía "),
        ("Pawcs Bos ", "Pắc Bó "),
        ("Puf Luoong ", "Pù Luông "),
        ("quowxn ", "quỡn "),
        ("quius ", "quíu "),
        ("quootj ", "quột "),
        ("giuooix ", "giuỗi "),
        ("giuowix ", "giưỡi "),
        ("ngueeu ngao ", "nguêu ngao "),
        ("leeng keeng ", "lêng kêng "),
        ("suyps ", "suýp "),
        ("vooocj ", "voọc "),
        ("booocs ", "boóc "),
        ("DDawks Lawks ", "Đắk Lắk "),
        ("Kroong ", "Krông "),
    ];
    for (keys, expected) in f02_cases {
        assert_eq!(type_word(keys), expected, "F02 failed for {keys:?}");
    }

    let f03_words = ["veneer", "veneers", "cocoon", "cocoons", "monsoon", "Canaan", "bowwow", "powwow"];
    for word in f03_words {
        let input = format!("{word} ");
        assert_eq!(
            type_word_with_restore(&input, true),
            input,
            "F03 restore=true failed for {word:?}"
        );
    }
    assert_eq!(type_word("monsooon "), "monsoon ");
    assert_eq!(type_word("bowws "), "bows ");
    assert_eq!(type_word("aww "), "aw ");

    let f04_words = [
        "barrel", "cherry", "horror", "hurry", "marry", "sorrow", "terrace", "terrain",
        "torrent", "turret", "truss", "tussle", "carrot", "berry", "parrot", "curry",
        "quarrel", "surrender", "corrupt", "currency", "terror", "horrible", "arrest",
        "barrier", "carrier", "daddy", "dodder", "diddy", "duddy", "riff", "tiff",
        "moss", "lass", "sass", "muss", "cuss", "buss", "hajj",
    ];
    for word in f04_words {
        let input = format!("{word} ");
        assert_eq!(
            type_word_with_restore(&input, true),
            input,
            "F04 restore=true failed for {word:?}"
        );
    }
    assert_eq!(type_word("herre "), "here ");
    assert_eq!(type_word("turrn "), "turn ");
    assert_eq!(type_word("loook "), "look ");
    assert_eq!(type_word("thiss "), "this ");

    let f05_cases = [
        ("vietres ", "viết "),
        ("vietrej ", "việt "),
        ("quocros ", "quốc "),
        ("thuocros ", "thuốc "),
        ("metres ", "metres "),
    ];
    for (keys, expected) in f05_cases {
        assert_eq!(type_word(keys), expected, "F05 failed for {keys:?}");
    }

    let mut macros = MacroTable::new();
    macros.insert("dc", "được");
    macros.insert("vn", "Việt Nam");
    macros.insert("aa", "Á Á");
    macros.insert("dd", "điện thoại");

    let mut m_eng = TelexEngine::new(macros.clone());
    assert_eq!(simulate_type(&mut m_eng, "aaa ").0, "aa ");
    assert_eq!(simulate_type(&mut m_eng, "ddd ").0, "dd ");
    assert_eq!(simulate_type(&mut m_eng, "aa ").0, "Á Á ");

    let mut dc_eng = TelexEngine::new(macros.clone());
    let (mut dc_s, _) = simulate_type(&mut dc_eng, "dc ");
    assert_eq!(dc_s, "được ");
    assert_eq!(
        simulate_backspace(&mut dc_eng, &mut dc_s),
        BackspaceOutcome::RestoredPreviousWord
    );
    let diff = dc_eng.feed_char('s');
    apply_diff(&mut dc_s, &diff);
    let diff = dc_eng.feed_boundary(' ');
    apply_diff(&mut dc_s, &diff);
    assert_eq!(dc_s, "đước ");

    let mut vn_eng = TelexEngine::new(macros.clone());
    let (mut vn_s, _) = simulate_type(&mut vn_eng, "vn ");
    assert_eq!(vn_s, "Việt Nam ");
    assert_eq!(
        simulate_backspace(&mut vn_eng, &mut vn_s),
        BackspaceOutcome::RestoredPreviousWord
    );
    let diff = vn_eng.feed_char('f');
    apply_diff(&mut vn_s, &diff);
    let diff = vn_eng.feed_boundary(' ');
    apply_diff(&mut vn_s, &diff);
    assert_eq!(vn_s, "Việt Nàm ");

    let mut vn_d_eng = TelexEngine::new(macros);
    let (mut vn_d_s, _) = simulate_type(&mut vn_d_eng, "vn ");
    for _ in 0..4 {
        let _ = simulate_backspace(&mut vn_d_eng, &mut vn_d_s);
    }
    assert_eq!(vn_d_s, "Việt ");
    for ch in ['d', 'd'] {
        let diff = vn_d_eng.feed_char(ch);
        apply_diff(&mut vn_d_s, &diff);
    }
    assert_eq!(vn_d_s, "Việt đ");
    let _ = simulate_backspace(&mut vn_d_eng, &mut vn_d_s);
    assert_eq!(vn_d_s, "Việt ");
    let diff = vn_d_eng.feed_char('k');
    apply_diff(&mut vn_d_s, &diff);
    let diff = vn_d_eng.feed_boundary(' ');
    apply_diff(&mut vn_d_s, &diff);
    assert_eq!(vn_d_s, "Việt k ");

    let f08_cases = [
        ("Hungf's ", "Hùng's "),
        ("Vieetj's ", "Việt's "),
        ("Dduwcs's ", "Đức's "),
        ("Hair's ", "Hải's "),
        ("Huowng's ", "Hương's "),
        ("there's ", "there's "),
        ("don't ", "don't "),
        ("won't ", "won't "),
        ("How's ", "How's "),
        ("Car's ", "Car's "),
        ("Dad's ", "Dad's "),
        ("Moon's ", "Moon's "),
        ("Town's ", "Town's "),
        ("'tooi' ", "'tôi' "),
    ];
    for (keys, expected) in f08_cases {
        assert_eq!(type_word(keys), expected, "F08 failed for {keys:?}");
    }
}

#[test]
fn bench_feed_key() {
    let mut macros = MacroTable::new();
    macros.insert("ko", "không");
    macros.insert("dc", "được");

    let mut engine = TelexEngine::new(macros);
    assert!(syllable_count() > 0);
    let _ = simulate_type(&mut engine, "tuongwr user ");
    engine.flush();

    let script: Vec<char> =
        "tuongwr vietej nguoiwf dduowcj tieengs hoaf thuys user window does case buffer return async struct ko dc "
            .chars()
            .collect();

    const TOTAL_KEYS: usize = 100_000;
    let mut samples_ns = Vec::with_capacity(TOTAL_KEYS);
    let mut emitted_chars = 0usize;
    let mut emitted_bs = 0usize;

    for i in 0..TOTAL_KEYS {
        let ch = black_box(script[i % script.len()]);
        let t0 = Instant::now();
        let diff = if ch.is_ascii_alphabetic() {
            engine.feed_char(ch)
        } else {
            engine.feed_boundary(ch)
        };
        let elapsed_ns = t0.elapsed().as_nanos() as u64;
        emitted_bs += black_box(diff.backspaces);
        emitted_chars += black_box(diff.text.len());
        samples_ns.push(elapsed_ns);
    }

    assert!(emitted_chars > TOTAL_KEYS, "work check: emitted_chars={emitted_chars}");
    assert!(emitted_bs > 10_000, "work check: emitted_bs={emitted_bs}");

    samples_ns.sort_unstable();
    let p50 = samples_ns[TOTAL_KEYS * 50 / 100];
    let p95 = samples_ns[TOTAL_KEYS * 95 / 100];
    let p99 = samples_ns[TOTAL_KEYS * 99 / 100];
    let max = samples_ns[TOTAL_KEYS - 1];
    println!(
        "bench_feed_key ({TOTAL_KEYS} keys, emitted_chars={emitted_chars}, emitted_bs={emitted_bs}): p50={p50} ns p95={p95} ns p99={p99} ns max={max} ns"
    );

    #[cfg(not(debug_assertions))]
    assert!(
        p99 <= 20_000,
        "release p99 latency {p99} ns exceeded 20 us (20_000 ns)"
    );
}

#[test]
fn p31_office_bilingual_email_url_formula_camelcase_doubles_and_raw_restore() {
    let mut macros = MacroTable::new();
    macros.insert("vn", "Việt Nam");
    macros.insert("ko", "không");

    for (input, expected) in [
        ("docs@company.com ", "docs@company.com "),
        ("contact@fpt.vn ", "contact@fpt.vn "),
        ("dantri.com.vn ", "dantri.com.vn "),
        ("xong. vn ", "xong. Việt Nam "),
        ("@Hungf ", "@Hùng "),
        ("https://docs.google.com/test/list ", "https://docs.google.com/test/list "),
        ("https://www.google.com ", "https://www.google.com "),
        ("www.google.com ", "www.google.com "),
        ("www.docs.company.vn ", "www.docs.company.vn "),
        ("(https://docs.google.com) chaoj ", "(https://docs.google.com) chạo "),
        ("=MAX(A1:A10) ", "=MAX(A1:A10) "),
        ("=NOW() ", "=NOW() "),
        ("=OR(A1,B1) ", "=OR(A1,B1) "),
        ("=ROW(A1) ", "=ROW(A1) "),
        ("=COS(0) ", "=COS(0) "),
        ("= cos ", "= có "),
        ("macOS ", "macOS "),
        ("eDocs ", "eDocs "),
        ("iS ", "iS "),
        ("vCard ", "vCard "),
        ("VIetej ", "VIệt "),
        ("VIETEJ NAM ", "VIỆT NAM "),
        ("wi-fi ", "wi-fi "),
        ("guwir ", "gửi "),
        ("nguwir ", "ngửi "),
    ] {
        let mut engine = TelexEngine::new(macros.clone());
        let (screen, _) = simulate_type(&mut engine, input);
        assert_eq!(screen, expected, "input={input:?}");
    }

    for word in ["passport", "passcode", "offsite", "offshore", "diffs", "errs", "ARR"] {
        let input = format!("{word} ");
        assert_eq!(
            type_word_with_restore(&input, true),
            input,
            "office double restore=true failed for {word:?}"
        );
    }

    let mut engine = TelexEngine::new(macros.clone());
    let (mut screen, _) = simulate_type(&mut engine, "docs");
    assert_eq!(screen, "dóc");
    let diff = engine.restore_raw_word().expect("active word should restore");
    apply_diff(&mut screen, &diff);
    assert_eq!(screen, "docs");
    assert!(engine.restore_raw_word().is_none());

    let mut committed_engine = TelexEngine::new(macros);
    let (mut screen2, _) = simulate_type(&mut committed_engine, "test ");
    assert_eq!(screen2, "tét ");
    let diff2 = committed_engine
        .restore_raw_word()
        .expect("committed word should restore");
    apply_diff(&mut screen2, &diff2);
    assert_eq!(screen2, "test ");
    assert!(committed_engine.restore_raw_word().is_none());
}

#[test]
fn p32_prefixed_macros_and_dynamic_date_time_tokens() {
    use wayland_vinput::engines::vi_telex::expand_dynamic_tokens_at;

    assert_eq!(
        expand_dynamic_tokens_at("{date} | {date_iso} | {date_vn} | {time}", 2026, 12, 24, 9, 5),
        "24/12/2026 | 2026-12-24 | ngày 24 tháng 12 năm 2026 | 09:05"
    );

    let mut macros = MacroTable::new();
    macros.insert(";sig", "Trân trọng,\nKim Long");
    macros.insert("/mail", "long@company.vn");
    macros.insert("q1", "Quý 1");

    let mut engine = TelexEngine::new(macros.clone());
    let (screen, _) = simulate_type(&mut engine, ";sig ");
    assert_eq!(screen, "Trân trọng,\nKim Long ");

    let mut engine2 = TelexEngine::new(macros.clone());
    let (screen2, _) = simulate_type(&mut engine2, ";unknown ");
    assert_eq!(screen2, ";unknown ");

    let mut engine3 = TelexEngine::new(macros.clone());
    let (screen3, _) = simulate_type(&mut engine3, "xong; tieeps ");
    assert_eq!(screen3, "xong; tiếp ");

    let mut engine4 = TelexEngine::new(macros.clone());
    let (screen4, _) = simulate_type(&mut engine4, "/mail ");
    assert_eq!(screen4, "long@company.vn ");

    let mut engine5 = TelexEngine::new(macros.clone());
    let (screen5, _) = simulate_type(&mut engine5, "q1 ");
    assert_eq!(screen5, "Quý 1 ");

    let mut engine6 = TelexEngine::new(macros.clone());
    let (screen6, _) = simulate_type(&mut engine6, "https://docs.google.com ");
    assert_eq!(screen6, "https://docs.google.com ");

    let mut engine7 = TelexEngine::new(macros.clone());
    let (screen7, _) = simulate_type(&mut engine7, ";sig ");
    assert_eq!(screen7, "Trân trọng,\nKim Long ");
    assert!(engine7.restore_raw_word().is_none());

    let mut engine8 = TelexEngine::new(macros);
    let _ = engine8.feed_char('=');
    assert!(wayland_vinput::engines::InputEngine::has_flushable_state(&engine8));
    let _ = engine8.deactivate();
    assert!(!wayland_vinput::engines::InputEngine::has_flushable_state(&engine8));
    let (screen8, _) = simulate_type(&mut engine8, "chaof ");
    assert_eq!(screen8, "chào ");
}
