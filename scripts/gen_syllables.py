#!/usr/bin/env python3

from pathlib import Path

BASE_VOWELS = {
    "a": ("a", "á", "à", "ả", "ã", "ạ"),
    "ă": ("ă", "ắ", "ằ", "ẳ", "ẵ", "ặ"),
    "â": ("â", "ấ", "ầ", "ẩ", "ẫ", "ậ"),
    "e": ("e", "é", "è", "ẻ", "ẽ", "ẹ"),
    "ê": ("ê", "ế", "ề", "ể", "ễ", "ệ"),
    "i": ("i", "í", "ì", "ỉ", "ĩ", "ị"),
    "o": ("o", "ó", "ò", "ỏ", "õ", "ọ"),
    "ô": ("ô", "ố", "ồ", "ổ", "ỗ", "ộ"),
    "ơ": ("ơ", "ớ", "ờ", "ở", "ỡ", "ợ"),
    "u": ("u", "ú", "ù", "ủ", "ũ", "ụ"),
    "ư": ("ư", "ứ", "ừ", "ử", "ữ", "ự"),
    "y": ("y", "ý", "ỳ", "ỷ", "ỹ", "ỵ"),
}

SHAPED = set("ăâêôơư")
SIX_TONES = (0, 1, 2, 3, 4, 5)
STOP_TONES = (1, 5)

BACK_ONSETS = [
    "", "b", "c", "ch", "d", "đ", "g", "h", "kh", "l", "m",
    "n", "ng", "nh", "ph", "r", "s", "t", "th", "tr", "v", "x",
]
FRONT_ONSETS = [
    "", "b", "ch", "d", "đ", "gh", "h", "k", "kh", "l", "m",
    "n", "ngh", "nh", "ph", "r", "s", "t", "th", "tr", "v", "x",
]
FRONT_CONSONANT_ONSETS = [o for o in FRONT_ONSETS if o != ""]
Y_ONSETS = ["", "h", "k", "l", "m", "s", "t", "v"]

OA_ONSETS = [
    "", "ch", "d", "đ", "g", "h", "kh", "l", "n", "ng", "nh", "s", "t", "th", "tr", "x",
]
OE_ONSETS = [
    "", "ch", "h", "kh", "l", "ng", "nh", "s", "t", "th", "tr", "x",
]
UA_CIRCUMFLEX_ONSETS = [
    "", "ch", "d", "h", "kh", "l", "n", "ng", "nh", "r", "s", "t", "th", "tr", "x",
]
UE_CIRCUMFLEX_ONSETS = [
    "", "ch", "h", "kh", "l", "ng", "nh", "s", "t", "th", "tr", "x",
]
UY_ONSETS = [
    "", "ch", "d", "h", "kh", "l", "n", "ng", "nh", "r", "s", "t", "th", "tr", "x",
]

BACK_OPEN_RIMES = [
    "a", "ai", "ao", "au", "ay", "am", "an", "ang", "anh",
    "ăm", "ăn", "ăng",
    "âu", "ây", "âm", "ân", "âng",
    "o", "oi", "om", "on", "ong",
    "ô", "ôi", "ôm", "ôn", "ông",
    "ơ", "ơi", "ơm", "ơn",
    "u", "ua", "ui", "um", "un", "ung",
    "uôi", "uôm", "uôn", "uông",
    "ư", "ưa", "ưi", "ưu", "ưm", "ưn", "ưng",
    "ươi", "ươu", "ươm", "ươn", "ương",
]
BACK_STOP_RIMES = [
    "ac", "ach", "ap", "at",
    "ăc", "ăp", "ăt",
    "âc", "âp", "ât",
    "oc", "op", "ot",
    "ôc", "ôp", "ôt",
    "ơp", "ơt",
    "uc", "up", "ut",
    "uôc", "uôp", "uôt",
    "ưc", "ưt",
    "ươc", "ươp", "ươt",
]

FRONT_OPEN_RIMES = [
    "e", "eo", "em", "en", "eng",
    "ê", "êu", "êm", "ên", "êng", "ênh",
    "i", "ia", "iu", "im", "in", "inh",
]
FRONT_STOP_RIMES = [
    "ec", "ep", "et",
    "êch", "êp", "êt",
    "ich", "ip", "it",
]

IE_OPEN_RIMES = ["iêu", "iêm", "iên", "iêng"]
IE_STOP_RIMES = ["iêc", "iêp", "iêt"]

YE_OPEN_RIMES = ["yêu", "yêm", "yên", "yêng"]
YE_STOP_RIMES = ["yêt"]

OA_OPEN_RIMES = [
    "oa", "oai", "oao", "oay", "oam", "oan", "oang", "oanh",
    "oăm", "oăn", "oăng",
]
OA_STOP_RIMES = ["oac", "oach", "oap", "oat", "oăc", "oăp", "oăt"]

OE_OPEN_RIMES = ["oe", "oeo", "oem", "oen", "oenh"]
OE_STOP_RIMES = ["oec", "oep", "oet"]

UA_CIRCUMFLEX_OPEN_RIMES = ["uân", "uâng", "uây"]
UA_CIRCUMFLEX_STOP_RIMES = ["uât"]

UE_CIRCUMFLEX_OPEN_RIMES = ["uê", "uêu", "uênh"]
UE_CIRCUMFLEX_STOP_RIMES = ["uêch"]

UY_OPEN_RIMES = ["uy", "uynh", "uyên"]
UY_STOP_RIMES = ["uych", "uyt", "uyêt"]

QU_OPEN_RIMES = [
    "a", "ai", "am", "an", "ang", "anh", "ao", "au", "ay",
    "ăm", "ăn", "ăng",
    "âm", "ân", "âng", "ây",
    "e", "en", "eo",
    "ê", "êm", "ên", "ênh",
    "i", "iu", "in", "inh",
    "o", "ơ", "ơn",
    "y", "ynh", "yu", "yên",
]
QU_STOP_RIMES = [
    "ac", "ach", "ap", "at",
    "ăc", "ăp", "ăt",
    "âc", "âp", "ât",
    "ec", "ep", "et",
    "êch", "êt",
    "ich", "ip", "it",
    "oc", "ot", "ôc", "ôt",
    "ych", "yt", "yêt",
]

GI_I_OPEN_RIMES = ["i", "im", "in", "inh"]
GI_I_STOP_RIMES = ["ich", "ip", "it"]

GI_OPEN_RIMES = [
    "a", "ai", "am", "an", "ang", "anh", "ao", "au", "ay",
    "ăm", "ăn", "ăng",
    "âm", "ân", "âng", "âu", "ây",
    "e", "em", "en", "eo",
    "ê", "êm", "ên", "êng", "ênh", "êu",
    "o", "oi", "om", "on", "ong",
    "ô", "ôi", "ôm", "ôn", "ông",
    "ơ", "ơi", "ơm", "ơn",
    "u", "ua", "ui", "um", "un", "ung",
    "uôi", "uôm", "uôn", "uông",
    "ư", "ưa", "ưi", "ưng",
    "ươi", "ươm", "ươn", "ương",
]
GI_STOP_RIMES = [
    "ac", "ach", "ap", "at",
    "ăc", "ăp", "ăt",
    "âc", "âp", "ât",
    "ec", "ep", "et",
    "êc", "êp", "êt",
    "oc", "op", "ot",
    "ôc", "ôp", "ôt",
    "ơp", "ơt",
    "uc", "up", "ut",
    "uôc", "uôt",
    "ưc", "ưt",
    "ươc", "ươp", "ươt",
]

SPARSE_RIME_GROUPS: list[tuple[list[str], list[str], tuple[int, ...]]] = [
    (["kh"], ["uya", "uyu"], SIX_TONES),
    (["b"], ["uyt"], STOP_TONES),
    (["t", "s"], ["uyp"], STOP_TONES),
    (["h", "kh", "th"], ["uơ"], SIX_TONES),
]

LOANWORDS = [
    "boong", "xoong", "coong", "coóng", "coòng", "loong", "loòng", "moong", "poong",
    "moọc", "soọc", "voọc", "boóc",
    "pin", "pô", "pít", "pơ", "pác", "pa", "pê", "pi",
    "pía", "pắc", "pù", "pú", "pờ", "pó", "pà", "pồ", "pố", "pế", "pở", "píc",
    "đắk", "lắk", "krông",
    "boa", "moa", "voan",
    "roạch", "roạt", "roẹt",
]

EXCLUDED_SYLLABLES = {
    "dóe", "doé", "nư", "să", "ră", "cáe", "báe", "úe", "ué", "uẻ", "ưin",
    "gô", "sê", "sêm", "sý", "sáy", "dáy", "sưởn", "xõa",
    "pát", "pót", "pải", "pể", "pổ",
    "kêp", "lôp", "rôt", "bôt", "mêt", "dêp",
    "cảt", "sỏt", "tẽt",
    "bim", "him", "mim", "nim", "vim",
    "dến", "tến", "thoé", "hoé", "vể", "mể", "mảo", "hảm", "tón",
    "nỏm", "rếu", "soả", "soà", "soẻ", "tãi", "tẻm", "thỏn", "toẻ", "tỏn",
    "ửa", "ữa", "ưởm", "ưởn", "ưởng", "ây",
    "ưi", "ứi", "ừi", "ửi", "ữi", "ựi",
    "ưm", "ứm", "ừm", "ửm", "ữm", "ựm",
    "ưn", "ứn", "ừn", "ửn", "ữn", "ựn",
}


def find_tone_index(rime: str) -> int:
    vowels = [idx for idx, ch in enumerate(rime) if ch in BASE_VOWELS]
    if not vowels:
        raise ValueError(f"No vowel in rime: {rime!r}")
    if len(vowels) == 1:
        return vowels[0]

    shaped = [idx for idx in vowels if rime[idx] in SHAPED]
    if len(shaped) >= 2:
        return shaped[1]
    if len(shaped) == 1:
        return shaped[0]

    has_coda = vowels[-1] + 1 < len(rime)
    if len(vowels) == 2:
        if has_coda:
            return vowels[1]
        pair = rime[vowels[0]] + rime[vowels[1]]
        if pair in ("oa", "oe", "uy"):
            return vowels[1]
        return vowels[0]

    return vowels[1]


def apply_tone(onset: str, rime: str, tone: int) -> str:
    idx = find_tone_index(rime)
    toned = BASE_VOWELS[rime[idx]][tone]
    return onset + rime[:idx] + toned + rime[idx + 1:]


def generate_syllables() -> list[str]:
    syllables: set[str] = set()

    def add_group(onsets: list[str], rimes: list[str], tones: tuple[int, ...]) -> None:
        for onset in onsets:
            for rime in rimes:
                for tone in tones:
                    word = apply_tone(onset, rime, tone)
                    if word not in EXCLUDED_SYLLABLES:
                        syllables.add(word)

    add_group(BACK_ONSETS, BACK_OPEN_RIMES, SIX_TONES)
    add_group(BACK_ONSETS, BACK_STOP_RIMES, STOP_TONES)

    add_group(FRONT_ONSETS, FRONT_OPEN_RIMES, SIX_TONES)
    add_group(FRONT_ONSETS, FRONT_STOP_RIMES, STOP_TONES)

    add_group(FRONT_CONSONANT_ONSETS, IE_OPEN_RIMES, SIX_TONES)
    add_group(FRONT_CONSONANT_ONSETS, IE_STOP_RIMES, STOP_TONES)

    add_group([""], YE_OPEN_RIMES, SIX_TONES)
    add_group([""], YE_STOP_RIMES, STOP_TONES)

    add_group(Y_ONSETS, ["y"], SIX_TONES)

    add_group(OA_ONSETS, OA_OPEN_RIMES, SIX_TONES)
    add_group(OA_ONSETS, OA_STOP_RIMES, STOP_TONES)

    add_group(OE_ONSETS, OE_OPEN_RIMES, SIX_TONES)
    add_group(OE_ONSETS, OE_STOP_RIMES, STOP_TONES)

    add_group(UA_CIRCUMFLEX_ONSETS, UA_CIRCUMFLEX_OPEN_RIMES, SIX_TONES)
    add_group(UA_CIRCUMFLEX_ONSETS, UA_CIRCUMFLEX_STOP_RIMES, STOP_TONES)

    add_group(UE_CIRCUMFLEX_ONSETS, UE_CIRCUMFLEX_OPEN_RIMES, SIX_TONES)
    add_group(UE_CIRCUMFLEX_ONSETS, UE_CIRCUMFLEX_STOP_RIMES, STOP_TONES)

    add_group(UY_ONSETS, UY_OPEN_RIMES, SIX_TONES)
    add_group(UY_ONSETS, UY_STOP_RIMES, STOP_TONES)

    add_group(["qu"], QU_OPEN_RIMES, SIX_TONES)
    add_group(["qu"], QU_STOP_RIMES, STOP_TONES)

    add_group(["g"], GI_I_OPEN_RIMES, SIX_TONES)
    add_group(["g"], GI_I_STOP_RIMES, STOP_TONES)

    add_group(["gi"], GI_OPEN_RIMES, SIX_TONES)
    add_group(["gi"], GI_STOP_RIMES, STOP_TONES)

    for onsets, rimes, tones in SPARSE_RIME_GROUPS:
        add_group(onsets, rimes, tones)

    for word in LOANWORDS:
        if word not in EXCLUDED_SYLLABLES:
            syllables.add(word)

    return sorted(syllables, key=lambda s: s.encode("utf-8"))


REQUIRED_VIETNAMESE = [
    "hoà", "hoè", "thuý", "uỷ", "toà", "loè", "huỷ", "oà", "oè", "thuỷ", "tuỳ", "nguỵ",
    "nhưng", "nhứng", "chưng", "hưng", "dưng", "bứng", "đưng", "khưng",
    "giúp", "giùm", "giãn", "giẫm", "giễu", "trộm", "xoay", "khuẩn", "huấn", "huệ", "muỗng",
    "ươm", "ướm", "ươn", "ướn", "ượn", "ngay", "ngày", "quễ",
    "lứng", "rứng", "thứng", "phứng",
    "bấm", "lỗi", "tra", "phần", "kĩ", "thói", "quen", "sửa", "xuống", "dòng",
    "kín", "đáo", "cục", "bộ", "giao", "diện", "giản",
    "bữa", "chọn", "chấm", "chứng", "chúng", "đúng", "dùng", "đưa", "gặp", "gần",
    "gọi", "hạnh", "phúc", "hiện", "khác", "khoảng", "kiểu", "lạnh", "lịch", "lòng",
    "lớn", "luôn", "lượng", "mang", "mạnh", "mềm", "mình", "mọi", "mức", "năm",
    "năng", "nghệ", "nghiêm", "nhỏ", "nhóm", "nhớ", "phát", "phản", "phương", "quản",
    "quan", "quay", "rõ", "rộng", "sáng", "sách", "sản", "sau", "sống", "sự",
    "tại", "tạo", "tập", "tất", "thấy", "theo", "thêm", "thích", "thiên", "thiết",
    "thông", "thời", "thực", "thương", "tiếp", "tìm", "tình", "toàn", "tốt", "trang",
    "tránh", "triển", "triệu", "trong", "trung", "trước", "tự", "tuyển", "ứng", "vào",
    "văn", "vấn", "vậy", "viết", "với", "vừa", "xây", "xem", "xuất",
    "quà", "quá", "quý", "quên", "quyền", "quyển", "quỷ", "quốc", "quỳnh", "quơ", "quở", "quăng", "quặc", "quỹ", "quỵu",
    "gì", "gỉ", "gín", "già", "giá", "giả", "gió", "giờ", "giữ", "giữa", "giường", "giêng", "giếng", "giết",
    "được", "người", "tưởng", "việt", "tiếng", "yêu", "muốn", "chuyển", "hoặc", "xuân", "huế",
    "gửi", "lửa", "cứu", "hươu", "rượu", "bướu", "khướu", "nhuộm", "chuột", "uống", "vuông",
    "chiều", "nhiều", "thiếu", "hiểu", "tiêu", "kiến", "tiền", "nghĩa", "nghiệp", "nghiêng", "nguyễn",
    "mái", "báo", "múa", "núi", "nói", "toán", "hoàng", "loét", "huỳnh", "suýt",
    "ngoài", "xoáy", "ngoèo", "khuỷu", "khuya", "ngoằn", "nguệch", "ngoạc", "khuếch", "khuâng",
    "xoong", "boong", "coóng", "buýt", "tuýt", "tuýp", "moọc", "soọc", "pin", "pô",
    "chữ", "chữa", "chỗ", "cũ", "cũng", "cỡ", "cõi", "cưỡi", "cưỡng", "kỹ", "kẽ", "khẽ",
    "phũ", "phẫu", "quãng", "sẵn", "sữa", "sẽ", "sĩ", "sỹ", "tĩnh", "trễ", "trữ", "xã", "xoã",
    "vẫn", "vững", "mỗi", "nỗi", "bỗng", "dễ", "lẽ", "mãi", "nữa", "những", "nghĩ",
    "xin", "chào", "không", "phải", "trường", "đường", "nước", "bước", "cười", "mười",
    "nghỉ", "lý", "mỹ", "tỷ", "vỹ", "hy",
    "ghế", "ghi", "ghét", "ghềnh", "kẻng", "xẻng", "béc", "khẹc",
    "doanh", "doạ", "doãn", "đoá", "đoàn", "noãn", "goá", "thuở", "huơ", "khuơ",
    "khoẻ", "khoét", "nhoè", "nhoẻn", "choè", "toẹt", "xoẹt", "oằn", "xoắn", "thoắt",
    "vàng", "bắt", "sắp", "sắt", "răng", "rắn", "phở", "chợ", "trời", "mới",
    "tối", "nổi", "đội", "câu", "đầu", "thầy", "giấy", "nếu", "đều", "kêu",
    "sâu", "xấu", "gấu", "ấm", "ẩn", "đất", "rất", "mất", "bật", "nhất", "chất",
    "bậc", "nhấc", "gấc", "mực", "nực", "sức", "tức", "đức", "trực", "vực",
    "dừng", "đứng", "gừng", "hứng", "lưng", "mừng", "ngưng", "rừng", "sưng",
    "từng", "thừng", "trứng", "ưng", "xứng", "bưu", "cừu", "hữu", "lưu", "mưu",
    "duyệt", "khuyến", "thuế", "luật", "chuẩn", "tuyết", "nguyệt", "thuyết", "huyết",
    "bạn", "học", "làm", "việc", "nhà", "máy", "tính", "gõ", "đẹp", "nhanh",
    "dàng", "chính", "xác", "hơn", "lần", "tiên", "trên", "chuỗi", "tiễn",
    "diễn", "hãy", "mẫu", "ngưỡng", "cửa", "mưa", "ngựa", "nhựa", "rửa",
    "biển", "điểm", "kiểm", "hiểm", "thẳng", "phẳng", "cảm", "ảnh", "cảnh", "tỉnh",
    "bảy", "nhảy", "chảy", "đẩy", "hỏi", "giỏi", "đổi", "của", "củi", "ngủ", "mở", "ở",
]

FORBIDDEN_COLLISIONS = [
    "dóe", "doé", "nư", "să", "ră", "cáe", "báe", "úe", "ué", "uẻ", "ưin",
    "gô", "sê", "sêm", "sý", "pát", "pót", "pải", "pể", "pổ",
    "kêp", "lôp", "rôt", "bôt", "mêt", "dêp", "cảt", "sỏt", "tẽt",
    "tươ", "sươ", "đươ", "sưởn", "tuo", "tie", "vie", "hoàa", "ây", "ưi",
]


def self_check(syllables: list[str]) -> None:
    syl_set = set(syllables)
    assert 6000 <= len(syllables) <= 18000, f"Expected 6000..=18000 syllables, got {len(syllables)}"
    unique_required = set(REQUIRED_VIETNAMESE)
    assert len(unique_required) >= 300, f"Need >=300 unique test words, got {len(unique_required)}"

    missing = [w for w in REQUIRED_VIETNAMESE if w not in syl_set]
    assert not missing, f"Missing required Vietnamese syllables: {missing}"

    collisions = [w for w in FORBIDDEN_COLLISIONS if w in syl_set]
    assert not collisions, f"Forbidden English collisions present: {collisions}"

    utf8_bytes = [s.encode("utf-8") for s in syllables]
    assert utf8_bytes == sorted(utf8_bytes), "Syllables are not sorted by UTF-8 byte order"
    assert len(syllables) == len(syl_set), "Duplicate syllables detected"

    max_len = max(len(s) for s in syllables)
    assert max_len <= 7, f"Unexpectedly long syllable (>7 chars): {max_len}"


def main() -> None:
    syllables = generate_syllables()
    self_check(syllables)

    repo_root = Path(__file__).resolve().parent.parent
    out_path = repo_root / "data" / "vi_syllables.txt"
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text("\n".join(syllables) + "\n", encoding="utf-8")
    print(f"Generated {len(syllables)} Vietnamese syllables -> {out_path}")


if __name__ == "__main__":
    main()
