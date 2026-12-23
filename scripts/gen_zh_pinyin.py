#!/usr/bin/env python3

import argparse
from collections import defaultdict
from pathlib import Path
import urllib.request

SOURCE_URL = (
    "https://raw.githubusercontent.com/rime/rime-pinyin-simp/master/pinyin_simp.dict.yaml"
)
MAX_SINGLE_CANDIDATES = 40
MIN_ZERO_WEIGHT_SINGLES = 12
MAX_PHRASES = 9500
MAX_PHRASE_CANDIDATES = 12
SKIPPED_SINGLE_SYLLABLES = frozenset({"m", "n", "hm"})
SYLLABLE_ALIASES = {
    "lue": "lve",
    "nue": "nve",
}

REQUIRED_SINGLES = {
    "wo": ("我",),
    "ni": ("你",),
    "ta": ("他", "她"),
    "de": ("的",),
    "shi": ("是", "世"),
    "le": ("了",),
    "zai": ("在",),
    "you": ("有",),
    "bu": ("不",),
    "ren": ("人",),
    "zhong": ("中",),
    "guo": ("国",),
    "hao": ("好",),
    "jie": ("界",),
    "nv": ("女",),
    "lv": ("绿", "旅"),
    "lve": ("略",),
    "nve": ("虐",),
    "yue": ("越",),
    "nan": ("南",),
    "han": ("汉",),
    "yu": ("语",),
    "wen": ("文",),
    "xie": ("谢",),
    "bei": ("北",),
    "jing": ("京",),
}

REQUIRED_TOP_PHRASES = {
    "ni'hao": "你好",
    "zhong'guo": "中国",
    "xie'xie": "谢谢",
    "shi'jie": "世界",
    "bei'jing": "北京",
    "shang'hai": "上海",
    "yue'nan": "越南",
    "zhong'wen": "中文",
    "han'yu": "汉语",
    "dian'nao": "电脑",
    "peng'you": "朋友",
    "gong'zuo": "工作",
    "xue'xi": "学习",
    "shen'me": "什么",
    "mei'you": "没有",
    "xi'huan": "喜欢",
    "shu'ru'fa": "输入法",
    "xi'an": "西安",
}


def normalize_syllable(raw: str) -> str | None:
    syl = raw.strip().lower().replace("u:", "v").replace("ü", "v")
    syl = SYLLABLE_ALIASES.get(syl, syl)
    if not syl or not syl.isascii() or not syl.isalpha():
        return None
    return syl


def read_source_text(input_path: Path | None) -> str:
    if input_path is not None:
        return input_path.read_text(encoding="utf-8")
    with urllib.request.urlopen(SOURCE_URL, timeout=60) as resp:
        return resp.read().decode("utf-8")


def parse_rime_dict(text: str) -> tuple[dict[str, dict[str, int]], dict[str, dict[str, int]]]:
    lines = text.splitlines()
    try:
        start_idx = lines.index("...") + 1
    except ValueError:
        start_idx = 0

    singles: dict[str, dict[str, int]] = defaultdict(dict)
    phrases: dict[str, dict[str, int]] = defaultdict(dict)

    for raw_line in lines[start_idx:]:
        line = raw_line.strip()
        if not line or line.startswith("#"):
            continue
        parts = line.split("\t")
        if len(parts) < 2:
            continue
        word = parts[0].strip()
        if not word or "," in word or "\t" in word:
            continue
        raw_syls = parts[1].strip().split()
        if not raw_syls:
            continue
        syls: list[str] = []
        valid = True
        for raw_syl in raw_syls:
            norm = normalize_syllable(raw_syl)
            if norm is None:
                valid = False
                break
            syls.append(norm)
        if not valid:
            continue
        raw_weight = parts[2].strip() if len(parts) >= 3 else ""
        weight = int(raw_weight) if raw_weight.isascii() and raw_weight.isdigit() else 0

        if len(syls) == 1:
            syl = syls[0]
            if syl in SKIPPED_SINGLE_SYLLABLES or len(word) != 1:
                continue
            prev = singles[syl].get(word, -1)
            if weight > prev:
                singles[syl][word] = weight
        elif 2 <= len(syls) <= 4:
            if len(word) != len(syls) or weight <= 0:
                continue
            key = "'".join(syls)
            prev = phrases[key].get(word, -1)
            if weight > prev:
                phrases[key][word] = weight

    return singles, phrases


def build_entries(
    singles: dict[str, dict[str, int]],
    phrases: dict[str, dict[str, int]],
) -> list[tuple[str, list[str], int]]:
    out: dict[str, tuple[list[str], int]] = {}

    for syl, word_weights in singles.items():
        ranked = sorted(word_weights.items(), key=lambda item: (-item[1], item[0]))
        kept: list[str] = []
        top_weight = 0
        for word, weight in ranked:
            if weight > 0 or len(kept) < MIN_ZERO_WEIGHT_SINGLES:
                if not kept:
                    top_weight = weight
                kept.append(word)
                if len(kept) >= MAX_SINGLE_CANDIDATES:
                    break
        if kept:
            out[syl] = (kept, top_weight)

    flat_phrases: list[tuple[int, str, str]] = []
    for key, word_weights in phrases.items():
        for word, weight in word_weights.items():
            flat_phrases.append((weight, key, word))
    flat_phrases.sort(key=lambda item: (-item[0], item[1], item[2]))

    selected_phrases: dict[str, list[tuple[int, str]]] = defaultdict(list)
    for weight, key, word in flat_phrases[:MAX_PHRASES]:
        bucket = selected_phrases[key]
        if len(bucket) < MAX_PHRASE_CANDIDATES:
            bucket.append((weight, word))

    for key, items in selected_phrases.items():
        items.sort(key=lambda item: (-item[0], item[1]))
        words = [word for _, word in items]
        top_weight = items[0][0]
        out[key] = (words, top_weight)

    entries = [(key, words, top_weight) for key, (words, top_weight) in out.items()]
    entries.sort(key=lambda item: item[0].encode("utf-8"))
    return entries


def format_entries(entries: list[tuple[str, list[str], int]]) -> str:
    return "".join(f"{key}\t{','.join(words)}\t{weight}\n" for key, words, weight in entries)


def self_check(entries: list[tuple[str, list[str], int]], rendered: str) -> None:
    raw_bytes = rendered.encode("utf-8")
    assert 150_000 <= len(raw_bytes) <= 350_000, (
        f"Expected dictionary size in 150..=350 KB, got {len(raw_bytes)} bytes"
    )

    keys = [key for key, _, _ in entries]
    key_bytes = [key.encode("utf-8") for key in keys]
    assert key_bytes == sorted(key_bytes), "Dictionary keys are not sorted by UTF-8 byte order"
    assert len(keys) == len(set(keys)), "Duplicate dictionary keys detected"

    by_key = {key: words for key, words, _ in entries}
    single_count = sum(1 for key in by_key if "'" not in key)
    assert single_count >= 400, f"Expected >= 400 single syllables, got {single_count}"

    for syl, expected_chars in REQUIRED_SINGLES.items():
        words = by_key.get(syl)
        assert words is not None, f"Missing required single syllable: {syl}"
        for ch in expected_chars:
            assert ch in words, f"Missing required character {ch!r} in syllable {syl!r}"

    for key, expected_top in REQUIRED_TOP_PHRASES.items():
        words = by_key.get(key)
        assert words is not None and words[0] == expected_top, (
            f"Expected {expected_top!r} at #1 for {key!r}, got {words!r}"
        )


def main() -> None:
    parser = argparse.ArgumentParser(
        description="Generate compact Simplified Chinese Pinyin dictionary from rime-pinyin-simp"
    )
    parser.add_argument("--input", type=Path, default=None)
    parser.add_argument("--output", type=Path, default=None)
    args = parser.parse_args()

    repo_root = Path(__file__).resolve().parent.parent
    out_path = args.output if args.output is not None else repo_root / "data" / "zh_pinyin.txt"

    source_text = read_source_text(args.input)
    singles, phrases = parse_rime_dict(source_text)
    entries = build_entries(singles, phrases)
    rendered = format_entries(entries)
    self_check(entries, rendered)

    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text(rendered, encoding="utf-8")
    print(
        f"Generated {len(entries)} Pinyin entries ({len(rendered.encode('utf-8'))} bytes) -> {out_path}"
    )


if __name__ == "__main__":
    main()
