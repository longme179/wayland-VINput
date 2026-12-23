const MAX_SYLLABLE_LEN: usize = 6;

pub const VALID_SYLLABLES: [&str; 414] = [
    "a", "ai", "an", "ang", "ao", "ba", "bai", "ban", "bang", "bao", "bei", "ben",
    "beng", "bi", "bian", "biao", "bie", "bin", "bing", "bo", "bu", "ca", "cai", "can",
    "cang", "cao", "ce", "cen", "ceng", "cha", "chai", "chan", "chang", "chao", "che", "chen",
    "cheng", "chi", "chong", "chou", "chu", "chua", "chuai", "chuan", "chuang", "chui", "chun",
    "chuo", "ci", "cong", "cou", "cu", "cuan", "cui", "cun", "cuo", "da", "dai", "dan",
    "dang", "dao", "de", "dei", "den", "deng", "di", "dia", "dian", "diao", "die", "ding",
    "diu", "dong", "dou", "du", "duan", "dui", "dun", "duo", "e", "ei", "en", "eng",
    "er", "fa", "fan", "fang", "fei", "fen", "feng", "fiao", "fo", "fou", "fu", "ga",
    "gai", "gan", "gang", "gao", "ge", "gei", "gen", "geng", "gong", "gou", "gu", "gua",
    "guai", "guan", "guang", "gui", "gun", "guo", "ha", "hai", "han", "hang", "hao", "he",
    "hei", "hen", "heng", "hong", "hou", "hu", "hua", "huai", "huan", "huang", "hui", "hun",
    "huo", "ji", "jia", "jian", "jiang", "jiao", "jie", "jin", "jing", "jiong", "jiu", "ju",
    "juan", "jue", "jun", "ka", "kai", "kan", "kang", "kao", "ke", "kei", "ken", "keng",
    "kong", "kou", "ku", "kua", "kuai", "kuan", "kuang", "kui", "kun", "kuo", "la", "lai",
    "lan", "lang", "lao", "le", "lei", "leng", "li", "lia", "lian", "liang", "liao", "lie",
    "lin", "ling", "liu", "lo", "long", "lou", "lu", "luan", "lue", "lun", "luo", "lv",
    "lve", "ma", "mai", "man", "mang", "mao", "me", "mei", "men", "meng", "mi", "mian",
    "miao", "mie", "min", "ming", "miu", "mo", "mou", "mu", "na", "nai", "nan", "nang",
    "nao", "ne", "nei", "nen", "neng", "ng", "ni", "nian", "niang", "niao", "nie", "nin",
    "ning", "niu", "nong", "nou", "nu", "nuan", "nue", "nuo", "nv", "nve", "o", "ou",
    "pa", "pai", "pan", "pang", "pao", "pei", "pen", "peng", "pi", "pian", "piao", "pie",
    "pin", "ping", "po", "pou", "pu", "qi", "qia", "qian", "qiang", "qiao", "qie", "qin",
    "qing", "qiong", "qiu", "qu", "quan", "que", "qun", "ran", "rang", "rao", "re", "ren",
    "reng", "ri", "rong", "rou", "ru", "ruan", "rui", "run", "ruo", "sa", "sai", "san",
    "sang", "sao", "se", "sen", "seng", "sha", "shai", "shan", "shang", "shao", "she", "shei",
    "shen", "sheng", "shi", "shou", "shu", "shua", "shuai", "shuan", "shuang", "shui", "shun",
    "shuo", "si", "song", "sou", "su", "suan", "sui", "sun", "suo", "ta", "tai", "tan",
    "tang", "tao", "te", "tei", "teng", "ti", "tian", "tiao", "tie", "ting", "tong", "tou",
    "tu", "tuan", "tui", "tun", "tuo", "wa", "wai", "wan", "wang", "wei", "wen", "weng",
    "wo", "wu", "xi", "xia", "xian", "xiang", "xiao", "xie", "xin", "xing", "xiong", "xiu",
    "xu", "xuan", "xue", "xun", "ya", "yan", "yang", "yao", "ye", "yi", "yin", "ying",
    "yo", "yong", "you", "yu", "yuan", "yue", "yun", "za", "zai", "zan", "zang", "zao",
    "ze", "zei", "zen", "zeng", "zha", "zhai", "zhan", "zhang", "zhao", "zhe", "zhei", "zhen",
    "zheng", "zhi", "zhong", "zhou", "zhu", "zhua", "zhuai", "zhuan", "zhuang", "zhui", "zhun",
    "zhuo", "zi", "zong", "zou", "zu", "zuan", "zui", "zun", "zuo",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SegmentToken {
    pub text: String,
    pub raw_start: usize,
    pub raw_end: usize,
    pub complete: bool,
}

pub fn canonical_syllable(syllable: &str) -> &str {
    match syllable {
        "lue" => "lve",
        "nue" => "nve",
        other => other,
    }
}

pub fn is_valid_syllable(s: &str) -> bool {
    VALID_SYLLABLES.binary_search(&s).is_ok()
}

pub fn is_syllable_prefix(s: &str) -> bool {
    if s.is_empty() || s.len() > MAX_SYLLABLE_LEN {
        return false;
    }
    let idx = VALID_SYLLABLES.partition_point(|&syl| syl < s);
    VALID_SYLLABLES
        .get(idx)
        .is_some_and(|syl| syl.starts_with(s))
}

#[derive(Clone, Copy)]
struct DpNode {
    penalty: usize,
    incomplete_tail: bool,
    count: usize,
    next: usize,
    complete_step: bool,
}

fn is_better(candidate: DpNode, current: DpNode) -> bool {
    (
        candidate.penalty,
        candidate.incomplete_tail,
        candidate.count,
    ) < (current.penalty, current.incomplete_tail, current.count)
}

fn segment_chunk(chunk: &str, base_offset: usize, out: &mut Vec<SegmentToken>) {
    if chunk.is_empty() {
        return;
    }

    let bounds: Vec<usize> = chunk
        .char_indices()
        .map(|(byte_idx, _)| byte_idx)
        .chain(std::iter::once(chunk.len()))
        .collect();
    let count = bounds.len() - 1;

    let mut dp = vec![
        DpNode {
            penalty: usize::MAX,
            incomplete_tail: true,
            count: usize::MAX,
            next: count,
            complete_step: false,
        };
        count + 1
    ];
    dp[count] = DpNode {
        penalty: 0,
        incomplete_tail: false,
        count: 0,
        next: count,
        complete_step: true,
    };

    for pos in (0..count).rev() {
        let mut best = DpNode {
            penalty: usize::MAX,
            incomplete_tail: true,
            count: usize::MAX,
            next: pos + 1,
            complete_step: false,
        };

        let max_end = (pos + MAX_SYLLABLE_LEN).min(count);

        for end in (pos + 1..=max_end).rev() {
            let slice = &chunk[bounds[pos]..bounds[end]];
            if is_valid_syllable(slice) {
                let tail = dp[end];
                let cand = DpNode {
                    penalty: tail.penalty,
                    incomplete_tail: tail.incomplete_tail,
                    count: tail.count.saturating_add(1),
                    next: end,
                    complete_step: true,
                };
                if is_better(cand, best) {
                    best = cand;
                }
            }
        }

        if count - pos <= MAX_SYLLABLE_LEN {
            let tail_slice = &chunk[bounds[pos]..bounds[count]];
            if !is_valid_syllable(tail_slice) && is_syllable_prefix(tail_slice) {
                let cand = DpNode {
                    penalty: 0,
                    incomplete_tail: true,
                    count: 1,
                    next: count,
                    complete_step: false,
                };
                if is_better(cand, best) {
                    best = cand;
                }
            }
        }

        for end in (pos + 1..max_end).rev() {
            let slice = &chunk[bounds[pos]..bounds[end]];
            if !is_valid_syllable(slice) && is_syllable_prefix(slice) {
                let tail = dp[end];
                let cand = DpNode {
                    penalty: tail.penalty.saturating_add(1),
                    incomplete_tail: true,
                    count: tail.count.saturating_add(1),
                    next: end,
                    complete_step: false,
                };
                if is_better(cand, best) {
                    best = cand;
                }
            }
        }

        let tail = dp[pos + 1];
        let fallback = DpNode {
            penalty: tail.penalty.saturating_add(2),
            incomplete_tail: true,
            count: tail.count.saturating_add(1),
            next: pos + 1,
            complete_step: false,
        };
        if is_better(fallback, best) {
            best = fallback;
        }

        dp[pos] = best;
    }

    let mut pos = 0;
    while pos < count {
        let node = dp[pos];
        let next = node.next.max(pos + 1).min(count);
        let byte_start = bounds[pos];
        let byte_end = bounds[next];
        out.push(SegmentToken {
            text: chunk[byte_start..byte_end].to_string(),
            raw_start: base_offset + byte_start,
            raw_end: base_offset + byte_end,
            complete: node.complete_step,
        });
        pos = next;
    }
}

pub fn segment_pinyin(raw: &str) -> Vec<SegmentToken> {
    let mut out = Vec::new();
    let bytes = raw.as_bytes();
    let mut chunk_start = 0;

    for (idx, &b) in bytes.iter().enumerate() {
        if b == b'\'' {
            if idx > chunk_start {
                segment_chunk(&raw[chunk_start..idx], chunk_start, &mut out);
            }
            chunk_start = idx + 1;
        }
    }

    if chunk_start < bytes.len() {
        segment_chunk(&raw[chunk_start..], chunk_start, &mut out);
    }

    out
}

pub fn format_preedit(raw: &str, tokens: &[SegmentToken]) -> String {
    if tokens.is_empty() {
        return raw.to_string();
    }
    let mut out = String::with_capacity(raw.len() + tokens.len());
    for (idx, token) in tokens.iter().enumerate() {
        if idx > 0 {
            out.push('\'');
        }
        out.push_str(&token.text);
    }
    if raw.ends_with('\'') {
        out.push('\'');
    }
    out
}
