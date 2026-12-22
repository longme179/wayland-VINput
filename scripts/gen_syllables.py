#!/usr/bin/env python3
"""Generate a deterministic, UTF-8 sorted inventory of valid Vietnamese syllables
using new-style tone placement (hoà, hoè, thuý, uỷ, toà, loè).

Models standard Vietnamese phonotactics:
- Orthographic complementarity (c/k, g/gh, ng/ngh, qu-, gi-, y/i, yê/iê)
- Onset-specific rime compatibility (labial dissimilation, sparse onsets)
- Stop-coda tone restriction (-c, -ch, -p, -t take Sac/Nang only)
- Tiered tone distribution with curated attested Hoi/Nga and sparse rimes
"""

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
FIVE_TONES = (0, 1, 2, 3, 5)
FOUR_TONES = (0, 1, 2, 5)
STOP_TONES = (1, 5)

ALL_BACK = [
    "", "b", "c", "ch", "d", "đ", "g", "h", "kh", "l", "m",
    "n", "ng", "nh", "ph", "r", "s", "t", "th", "tr", "v", "x",
]
CORE_BACK = [
    "b", "c", "ch", "d", "đ", "g", "h", "kh", "l", "m",
    "n", "ng", "nh", "ph", "r", "s", "t", "th", "tr", "v", "x",
]
ALL_FRONT = [
    "", "b", "ch", "d", "đ", "h", "k", "kh", "l", "m",
    "n", "nh", "ph", "r", "s", "t", "th", "tr", "v", "x",
]
CORE_FRONT = [
    "b", "ch", "d", "đ", "h", "k", "kh", "l", "m",
    "n", "nh", "ph", "r", "s", "t", "th", "tr", "v", "x",
]

# Tier 1: Ultra-productive rimes with 5 tones (Ngang, Sac, Huyen, Hoi, Nang);
# attested Nga syllables live in ATTESTED_SYLLABLES.
TIER1_BACK: dict[str, list[str]] = {
    "a": ALL_BACK,
    "ai": ALL_BACK,
    "an": ALL_BACK,
    "ang": ALL_BACK,
    "ao": ALL_BACK,
    "o": ALL_BACK,
    "ô": ALL_BACK,
    "ơ": [o for o in ALL_BACK if o not in ("ng",)],
    "u": ALL_BACK,
}
TIER1_FRONT: dict[str, list[str]] = {
    "e": ALL_FRONT,
    "ê": ALL_FRONT,
    "i": ALL_FRONT,
}

# Tier 2: Productive open/nasal rimes with 4 core tones (Ngang, Sac, Huyen, Nang);
# genuine Hoi and Nga words are included in ATTESTED_SYLLABLES.
TIER2_BACK: dict[str, list[str]] = {
    "am": [o for o in ALL_BACK if o not in ("g", "ph", "v")],
    "anh": ALL_BACK,
    "au": [o for o in CORE_BACK if o not in ("ph", "v")],
    "ay": [o for o in CORE_BACK if o not in ("g", "ng")],
    "ăn": [o for o in ALL_BACK if o not in ("ph",)],
    "âm": [o for o in ALL_BACK if o not in ("ph", "v")],
    "ân": ALL_BACK,
    "âu": [o for o in ALL_BACK if o not in ("ph",)],
    "ây": [o for o in ALL_BACK if o not in ("ph",)],
    "oi": [o for o in ALL_BACK if o not in ("ph",)],
    "on": [o for o in ALL_BACK if o not in ("ph",)],
    "ong": ALL_BACK,
    "ôi": [o for o in ALL_BACK if o not in ("ph",)],
    "ông": ALL_BACK,
    "ung": ALL_BACK,
}
TIER2_FRONT: dict[str, list[str]] = {
    "en": [o for o in CORE_FRONT if o not in ("ph", "v")],
    "eo": [o for o in CORE_FRONT if o not in ("ph",)] + ["gh", "ngh"],
    "ên": [o for o in ALL_FRONT if o not in ("ph",)],
    "in": [o for o in CORE_FRONT if o not in ("ph",)] + ["", "gh", "ngh"],
    "inh": ALL_FRONT,
    "iên": [o for o in CORE_FRONT if o not in ("r",)] + ["ngh"],
}

# Productive stop-coda rimes (Sac/Nang only).
STOP_RIMES: dict[str, list[str]] = {
    "ac": ALL_BACK,
    "ach": [o for o in ALL_BACK if o not in ("g", "ng")],
    "ap": [o for o in CORE_BACK if o not in ("v",)],
    "at": ALL_BACK,
    "ăt": [o for o in ALL_BACK if o not in ("ph",)],
    "ât": ALL_BACK,
    "oc": ALL_BACK,
    "ot": ALL_BACK,
    "ôc": [o for o in ALL_BACK if o not in ("ph",)],
    "ôt": ALL_BACK,
    "ơt": ALL_BACK,
    "uc": ALL_BACK,
    "ut": ALL_BACK,
    "ưc": [o for o in ALL_BACK if o not in ("g",)],
    "ươc": [o for o in ALL_BACK if o not in ("g",)],
    "et": ALL_FRONT + ["gh", "ngh"],
    "êt": ALL_FRONT + ["gh", "ngh"],
    "ich": ALL_FRONT + ["ngh"],
    "it": ALL_FRONT + ["gh", "ngh"],
    "iêt": CORE_FRONT + ["ngh"],
    "oac": ["", "ch", "h", "kh", "l", "ng", "nh", "t", "th", "x"],
    "oach": ["", "ch", "h", "kh", "l", "ng", "nh", "r", "s", "t", "th", "x"],
    "oat": ["", "ch", "đ", "h", "kh", "l", "ng", "nh", "s", "t", "th", "x"],
    "oăc": ["h", "ng", "x"],
    "oăt": ["", "ch", "h", "kh", "l", "ng", "nh", "s", "t", "th", "x"],
    "oet": ["", "ch", "h", "kh", "l", "ng", "nh", "s", "t", "th", "tr", "x"],
    "uât": ["", "ch", "h", "kh", "l", "s", "t", "th", "tr", "x"],
    "uêch": ["", "h", "kh", "l", "ng", "t", "x"],
    "uych": ["", "h", "kh", "l", "ng", "t", "x"],
    "uyt": ["", "b", "h", "kh", "l", "s", "t", "th", "x"],
    "uyêt": ["", "ch", "d", "h", "kh", "l", "ng", "nh", "s", "t", "th", "tr", "x"],
    "yêt": [""],
}

GH_OPEN = ["e", "en", "ê", "ên", "i"]
NGH_OPEN = ["e", "en", "ê", "ên", "i", "inh"]

QU_STOP = ["ac", "ach", "ap", "at", "ăc", "ăp", "ăt", "âc", "ât", "et", "êch", "êt", "it", "ôc", "ych", "yt", "yêt"]
QU_OPEN = ["a", "ai", "an", "ang", "anh", "ao", "au", "ay", "ăn", "ăng", "ân", "âng", "ây", "e", "en", "eo", "ê", "ên", "i", "ơ", "y", "ynh", "yên"]

GI_STOP = ["ac", "ach", "ap", "at", "ăc", "ăt", "âc", "âp", "ât", "ep", "et", "êt", "oc", "op", "ot", "ôc", "ôt", "ơp", "ơt", "uc", "ut", "uôc", "ưc", "ưt", "ươc"]
GI_OPEN = ["a", "ai", "am", "an", "ang", "anh", "ao", "au", "ay", "ăng", "âm", "ân", "âu", "ây", "eo", "ê", "êng", "o", "oi", "on", "ong", "ô", "ôi", "ôn", "ông", "ơ", "ơi", "ơn", "u", "ui", "un", "ung", "ương"]

# Curated attested vocabulary for sparse rimes, diphthongs, medial rimes,
# loanwords, and genuine Hoi/Nga syllables on Tier-2 / sparse rimes.
ATTESTED_SYLLABLES = """
ư ứ ừ ử ự bư bứ bừ bự cư cứ cừ cử cự chư chứ chừ chử chữ chự dư dứ dừ dữ dự đư đứ đừ đự gừ hư hứ hừ hử hự khư khứ khừ khử khự lư lứ lừ lử lữ lự nữ nự ngư ngứ ngừ ngử ngữ ngự như nhứ nhừ nhử nhữ nhự sư sứ sừ sử sự tư tứ từ tử tự thư thứ thừ thử thữ thự trư trứ trừ trử trữ trự xư xứ xừ xử xữ xự
ưa ứa ừa ựa bưa bứa bừa bửa bữa bựa cưa cứa cửa cữa cựa chưa chứa chừa chửa chữa dưa dứa dừa dựa đưa đứa đừa hứa khứa lưa lứa lừa lửa lữa lựa mưa mứa nưa nứa nửa nữa ngưa ngứa ngừa ngửa ngựa nhựa rưa rửa rữa sưa sửa sữa tưa tựa thưa thừa thửa trưa vừa vữa vựa xưa xứa
buôn buốn buồn cuôn cuốn cuồn cuộn chuôn chuồn khuôn luôn luồn muôn muốn muộn nguồn suôn tuôn tuồn thuôn xuôn
uống uổng uỗng buông buồng cuống cuồng cuộng chuông chuồng chuộng guồng huông huống khuông luông luống luồng muông muống muồng ruông ruộng suông tuông tuồng thuông thuồng truông vuông xuông xuống
ỉa bia bìa bía bỉa bịa chia chìa chía chỉa chĩa dĩa đĩa kìa kia khía lia lìa mía mỉa nia nghĩa phía ria rìa tia tía tỉa thìa tria via vỉa vía xía xỉa
biêu biếu biểu chiêu chiếu chiều diêu diều diễu điệu điêu điếu điều điểu hiêu hiếu hiểu hiệu kiêu kiếu kiều kiểu kiệu khiêu khiếu khiều liêu liếu liều liễu liệu miêu miếu miều niêu nhiều nhiễu phiêu phiếu riêu siêu tiêu tiếu tiều tiểu tiễu thiệu thiêu thiếu thiều thiểu triêu triều triệu xiêu
om óm òm ỏm bom bóm com cóm còm chom chóm chòm chỏm dom dóm dòm đom đóm gom góm hom hóm hòm hỏm khom khóm lom lóm lòm lỏm mom móm mòm mỏm nom nóm ngom nhom nhóm nhòm nhỏm rom róm ròm rỏm som sóm tom tóm tòm tỏm thom thóm trom tróm vòm xom xóm xòm
bùn bún bủn bũn chun chùn cùn cún cũn đun đùn đụn hun hùn lun lùn lủn lụn mun mùn mủn nun nùn nhũn nhùn phun run rùn rủn sun sùn sủn tun tùn tủn thun trùn vun xun
ăm ắm ằm ẳm ẵm ặm băm bằm bẳm bặm căm cắm cằm cặm chăm chấm chằm chặm dăm dằm dặm đăm đắm đằm đẳm đặm găm gắm gặm hăm hắm hầm hặm khăm khằm lăm lắm lằm lẳm mắm mằm năm nắm nằm nẵm nặm ngăm ngắm nhăm nhắm nhằm răm rắm săm sắm tăm tắm tằm thăm thắm thằm trăm trầm xăm
bâng bầng câng châng dâng đâng đẩng gâng hâng hẩng hẫng khâng khẩng lâng lẩng lẫng nâng nẩng ngâng ngẩng sâng tầng tâng thâng trâng vâng vầng vẫng
ôm ốm ồm ổm ộm bôm côm cốm cộm chôm chốm chồm chộm dổm đôm đốm đồm gôm gồm hôm hốm hồm hộm khôm lôm lốm lồm lổm lộm mồm nôm nốm nồm nổm nộm nhôm nhóm nhồm rôm rốm sôm tôm tốm tồm tổm trôm trốm xôm xốm
ơm ớm ờm ởm ỡm ợm bơm bớm bờm cơm cớm cợm chơm chớm chờm chởm đơm đớm gơm gớm hơm hớm lơm lớm lờm lởm mớm mờm nơm nớm ngờm nhơm nhờm rơm rớm rờm rởm sơm sớm sờm sợm tơm tớm tởm thơm thớm trơm trợm xơm
um úm ùm ủm ũm ụm bum búm bùm bụm cum cúm cùm củm cụm chum chúm chùm chủm chụm dum dúm dùm đum đúm đùm đủm đụm gùm hum húm hùm hủm khum lum lúm lùm lủm lụm mum múm mùm mủm num núm ngủm ngụm nhum nhúm nhùm nhủm rum rúm rùm sum súm sùm tum túm tùm tủm tụm thum thúm thùm trum trúm trùm trụm xum xúm xùm xụm
em ém èm ẻm ẹm bem bèm chem chém chèm dem đem đém ghem ghém ghèm hem hém hèm hẻm kem kém kèm kẹm khem khém khèm lem lém lèm lẻm lẹm mem mém mèm nem ném nèm nhem nhém nhèm nhẹm rem rèm sem sém tem tém tèm them thém thèm thẻm trem xem xém
êm ếm ềm ểm ệm chêm dệm đêm đếm đềm đểm đệm hểm kềm khềm lểm mềm mếm nêm nếm nền nệm nhệm rềm thêm thếm thềm tiêm xêm
ênh ếnh ềnh ểnh ệnh bênh bếnh bềnh bệnh chênh chếnh chềnh chệnh dềnh đênh đếnh ghênh ghềnh hênh hềnh kênh kếnh kềnh kệnh khênh khếnh khềnh khểnh khễnh khệnh lênh lếnh lềnh lệnh mênh mệnh nềnh nghênh nghềnh nghểnh nghễnh nhênh nhếnh nhềnh phênh phềnh rênh rềnh sênh sềnh tênh tếnh tềnh tệnh thênh thếnh thềnh trênh trếnh vênh vếnh vềnh vểnh vệnh xênh
im ím ìm ỉm ĩm ịm bìm bỉm chim chím chìm chĩm dim dìm đim đìm ghim ghím him hím kim kím kìm kỉm khim lim lím lìm lỉm lịm mỉm nim nìm nhim nhím nhìm phim phím phìm rim rím rìm sim sím tim tím tìm tỉm thim trim trĩm xim xím xỉm
ắc ặc bắc bậc bặc cắc cặc chắc chặc dắc dặc đắc đặc gắc gặc hắc khắc khặc lắc lặc mắc mặc nắc ngắc nhắc rắc rặc sắc sặc tắc tặc thắc trắc xắc
ắp ặp bắp bặp cắp cặp chắp chặp dắp đắp gắp gặp hấp khắp lắp lặp mắp nắp ngập nhắp rắp sắp sặp tắp thắp trắp xắp
ấc ậc bậc bấc cấc cậc dấc đấc gấc hấc khấc lấc nấc ngấc nhấc phấc rấc sấc tấc thấc trấc vấc xấc
ấp ập bấp bập cấp cập chấp chập dập đập gấp gặp hấp khấp lấp lập mấp nấp ngập nhập phấp phập rấp sấp sập tấp tập thấp thập trấp vấp xấp
óp ọp bóp cóp cọp chóp chọp dọp đóp góp gọp hóp họp khóp khọp lóp lọp móp mọp nóp ngóp nhóp róp rọp sóp tóp tọp thóp xóp
ốp ộp bốp bộp cốp cộp chốp chộp dộp đốp độp gộp hộp khộp lốp lộp mốp nộp ngộp rộp sộp tốp xốp
ớp ợp bớp chớp chợp đớp đợp hớp hợp khớp khợp lớp lợp mớp ngớp nhớp nhợp rớp rợp sớp tớp tợp thớp vớp xớp
úp ụp búp bụp cúp cụp chúp chụp đụp húp hụp lúp lụp múp núp ngụp nhụp súp sụp túp tụp thụp trụp xụp
ép ẹp bép bẹp chép chẹp dép dẹp đép đẹp ghép ghẹp hép hẹp kép kẹp khép khẹp lép lẹp mép mẹp nép nẹp nhép nhẹp phép phẹp rép rẹp sép sẹp tép tẹp thép thẹp trép xép xẹp
ếp ệp bếp bệp chếp kếp khếp lếp nếp nhếp sếp tếp thếp xếp xệp
íp ịp bíp bịp chíp chịp díp dịp đíp híp hịp kíp kịp khíp líp lịp míp níp nhíp nhịp phíp ríp síp típ tịp thíp tríp xíp
éc ẹc béc bẹc chéc chẹc kéc khéc khẹc léc méc nhéc nhẹc phéc phẹc réc téc tẹc xéc xẹc
ếch ệch bệch chếch chệch đếch ếch ghếch hếch kếch khếch lếch lệch mếch nghếch nhếch phếch rếch sếch tếch thếch trệch vếch xếch
ứt ựt bứt cứt chứt dứt dựt đứt hứt lứt mứt nứt ngứt nhứt phứt rứt sứt sựt tứt tựt thứt trứt vứt xứt
uốc uộc buộc cuộc chuốc chuộc đuốc guốc guộc luộc ruốc ruộc tuốc tuộc thuốc thuộc truốc
uốt uột buốt buột chuốt chuột luột muốt nuốt ruột suốt tuốt tuột vuốt
ướt ượt lướt lượt mướt mượt rượt sướt thướt trượt ướt vượt xượt
ướp ượp bướp cướp chướp đượp lượp mướp nượp rượp tướp
iếc iệc biếc chiếc diệc điếc giếc liếc nhiếc tiếc tiệc việc xiếc
iếp iệp chiếp diệp điệp hiếp hiệp kiếp khiếp liếp nghiệp nhiếp tiếp tiệp thiếp thiệp
bưởi cười cưới cưỡi dưới đười hươi lưới lười lưỡi mười mươi ngươi người rươi rười rưới rưỡi sưởi tươi tưới tưởi ươi
buổi buồi chuỗi chuối chuôi cuối cuội cuồi duỗi đuổi đuôi nguôi nguội muỗi muối muội nuôi ruồi ruỗi suối tuổi tuồi xuôi
bươn chườn dướn đườn gươn hươn lươn lườn lượn mươn mượn nươn phưỡn rươn rướn sườn tươn trườn ườn vươn vườn vượn xươn
bướm cườm đượm gươm hườm lươm lượm mườm nườm rươm rườm tươm tượm
buồm chuôm cuồm luộm muồm nhuộm ruộm tuồm
bêu bều bệu chêu chều đều đếu ếu hều kêu kếu khêu khều lêu lều mếu nêu nếu nghêu nhều phều phễu rêu sếu têu tếu tều tễu thêu thều trêu trếu vêu vều xêu
bĩu bỉu chịu chíu chìu dịu díu đìu hiu hỉu kĩu khịu líu lìu lịu mỉu níu nịu nhíu nhịu phịu rìu ríu síu tíu tịu thiu thìu trĩu víu xíu xỉu xịu ỉu
biếm chiêm chiếm diêm diễm điềm điểm hiềm hiếm hiểm kiêm kiểm kiếm kiềm kiệm khiếm liêm liếm liềm liệm miếm niềm niệm nghiêm nghiễm nghiệm nhiềm nhiễm nhiệm phiếm riềm tiêm tiệm tiềm thiêm thiểm triềm viêm xiêm yểm yếm
biếng biềng chiêng chiềng diềng điếng giêng giếng giềng khiêng kiêng kiềng liêng liệng miệng miếng nghiêng nghiếng nghiềng riêng siêng tiếng tiềng thiêng viếng xiềng yểng
bươu bướu hươu khướu lựu mưu ngưu rượu tướu bưu cứu cừu hữu khứu lưu sưu tửu trừu ưu
chửi gửi ngửi ửi cữn lửn gừm hừm ừm
beng chẻng kẻng khẻng leng lẹng mèng phèng reng xeng xẻng
y ý ỳ ỷ ỹ ỵ hy hý hỳ hỷ hỹ hỵ ky ký kỳ kỷ kỹ kỵ ly lý lỳ lỷ lỹ lỵ my mỳ mỹ mỵ sỹ sỵ sỳ sỷ ty tý tỳ tỷ tỹ tỵ vy vỹ
yên yến yền yển yễn yện yêu yếu yều yểu yễu yệu
oa oá oà oả oã oạ hoa hoá hoà hoả hoã hoạ loa loá loà loả thoa thoá thoà thoả toà toả toá xoa xoá xoà xoả xoã doa doạ đoá đoà goá khoa khoá khoà khoả ngoa ngoạ nhoà nhoá soa soá
oai oái oài oải oại hoài hoại khoai khoái loài loại ngoài ngoại thoái thoải toại xoài
oàm oạp ngoạm ngoạp oao ngoao ngoào ngoáo
oan oán oàn oản oạn choàn choán doãn đoàn đoán đoạn đoản hoàn hoán hoãn hoạn khoan khoán khoản khoàn loan loán loạn ngoan ngoạn noãn soạn toàn toán toan toản thoan thoản xoan
oang oảng choàng choáng choạng đoảng đoàng hoàng hoảng hoạng hoang khoang khoảng khoáng loang loảng loạng ngoang soàng soạng thoang thoáng thoảng toang toàng toảng xoàng
oanh oánh choành doanh hoành hoánh khoanh loanh toanh xoành
oay oáy hoáy loay ngoáy thoáy xoáy
oằn choăn hoằn khoăn loăn ngoằn thoăn xoăn xoắn
hoằm ngoằm xoằm
oăng choăng hoằng khoằng loằng ngoằng thoăng xoằng
oe oé oè oẻ oẽ oẹ choe choé choè hoe hoé hoè khoe khoẻ khoé khoè loe loé loè ngoe ngoẻ ngoé ngoè nhoe nhoè soe soè toe toé toè thoe thoé thoè xoe xoè xoé
oen hoen hoẻn khoen loen loẻn ngoen ngoẻn nhoẻn toen toẻn xoen xoẻn
oeo khoeo ngoeo ngoèo ngoéo ngoẹo ngoẻo
uân uẩn chuẩn huân khuân luân luận nhuần nhuẫn thuần thuẫn tuần tuân tuẫn xuân
khuâng
huây khuấy khuây nguẩy nguây
uê uế uề uể chuê huê huế huề khuê luê nguê nhuế suê thuê thuế tuệ tuế xuê xuề
huênh khuênh luênh nguênh tuênh xuềnh
uy uý uỳ uỷ uỹ uỵ chuỳ huy huý huỳ huỷ huỹ huỵ khuỵ luỹ luỵ nguỵ nhuỵ suy suý suỳ thuỷ thuý thuỳ tuỳ tuý tuỷ tuy xuý
khuya khuỷu
huynh huỳnh khuynh luynh quỳnh quynh tuynh uynh
tuýp
uyên uyển chuyên chuyển chuyện chuyền chuyến duyên huyền huyễn huyện khuyến khuyển luyện luyến nguyên nguyền nguyễn nguyện nhuyễn suyễn thuyền thuyên truyền truyện tuyển tuyến tuyền xuyên xuyến
huơ thuở
boong xoong coong coóng coòng loong loòng moong poong moọc soọc rơ
pin pô pít pơ pác pa pê pi boa moa voan
gì gỉ gín gí gĩ gị gìn ginh gịp giết giền giếm giếc giữa giường giương giướng giuộc giuốc giuồng giỏm giồm giỡm giở giả giỏ giỏi giải giãi giỡn giật giấm
chữ chữa chỗ chũm chẽ chẽn chễm chĩ chĩa chững chưỡng chuỗi chuỗm
cũ cũng cũn cũi cỡ cỡn cõi cỗi cưỡi cưỡng cữ cữa cẫng cẫm cuỗi cuỗm
kỹ kẽ kẽm kẽo kễnh kĩ kĩu
khẽ khễnh khĩ khũ khuỹu khuyễn khưỡn khiễn
phũ phỡn phưỡn phẫm phẫn phẫu phũng phiễn
quỹ quãng quẫy quẫn quỡ quẽ quĩ quễn quằm quẩm quở quờ quơ quẻ quẻn quẩy quả quải quản quảng quảnh
sẵn sữa sẽ sẽo sĩ sãi sẫm sững sưỡn suỹ suyễn suỗi suỗm siễn sướng
tĩnh tễ tẽn tũn tỹ tĩ tẫn tẫm tững tuẫn tuỹ tiễn tiễu tuyễn tuỗi tuỗm tưởng
thũ thũng thẫn thẫm thễu thĩ thuẫn thuỹ thữ thững thiễn thuyễn thưỡng
trĩ trễ trẫm trẫy trữ trũng trỡn trũi trưỡn triễn trưỡng
xã xẽ xoã xũ xữ xẫy xẫm xẫn xũng xỗi xỡi xễu xĩn xuyễn xiễn xuỗi xuỗm xưỡng
ẵm ỡm ũng ẫm ẫn ũ ĩ ỹ ễn ễu ưỡn uỗng
bỗng bỡn bẫm bẽn bẽo bĩm bão bãi bã bõ bỗ bỡ bũ bữa bữ bẵm bẫng bững
dẫn dẫm dũng dưỡng dĩm diễn dễ dãy dã dãi dõ dỗi đỡ dữ dữa dững dẵm
đẫm đẫn đũng đưỡn điễn đã đãi đỡ đỗ đũa đũ đữ đững đẽo đẽn đễnh
gẫm gỗ gõ gãy gãi gỡ gũi gưỡng gữ gẫng gẵm gĩn
hẫng hẫm hững hỡi hãi hão hãng hỗ hỗn hữ hữa hũ hễn hễu hĩm
lẫn lẫm lững lưỡng lỗi lõm lỡ lữ lữa lũ lũi lễ lẽ lễn lễu lĩnh lĩm lĩu lẫng lãi lã lãm lãng lãnh
mẫu mẫn mẫm mũng mưỡng mỗi mõm mỡ mũ mũi mữ mữa mẽ mễ miễn mĩm mãn mã mãi mãng mảnh
nẫn nẫm nũng nữa nữ nỗ nỡ nãy nãi nã não nẽ nễ niễn những nhũng nhẫn nhẫm nhữ nhữa nhũ nhũi nhỡ nhỗ nhẽ nhễ nhiễn nhuyễn nhãi nhã nhão nhãng nhảnh nhĩnh nhũn
ngẫm ngẫu ngỗng ngỡ ngỡn ngỗ ngã ngãi ngão ngãng ngãnh ngữ ngữa ngũ ngũi ngưỡng ngưỡn nghẽn nghễnh nghễ nghĩ nghĩa nghiễm
rỗng rỗi rỡ rưỡn rữa rũ rũi rễ rẽ rễn rễu rĩnh rã rãi rão rãng rãnh rẫm rẫn rững
vẫn vẫm vững vỗ vỡ vẽ vễ vĩ vĩnh viễn vãi vã vãng vãnh vũ vữa vữ vẫng vỗng vũng
ảm cảm đảm giảm hảm khảm lảm mảng nhảm sảm thảm trảm
ảnh bảnh cảnh chảnh hảnh khảnh lãnh mảnh nhánh phảnh rảnh sảnh tảnh thảnh tránh
bảy chảy đẩy gảy nhảy xảy tẩy thảy vảy
bẳn hẳn khẳn lẳn mẳn nhẳn tẳn thẳn vẳn
ẩn bẩn cẩn đẩn hẩn khẩn lẩn mẩn ngẩn nhẩn phẩn rẩn sẩn tẩn thẩn vẩn
ẩu bẩu cẩu chẩu dẩu đẩu gẩu hẩu khẩu lẩu mẩu ngẩu nhẩu tẩu trẩu
bẩy cẩy chẩy đẩy gẩy hẩy khẩy lẩy mẩy nẩy ngẩy nhẩy phẩy rẩy sẩy tẩy thẩy trẩy vẩy xẩy
hỏi giỏi mỏi tỏi sỏi thỏi chỏi cỏi lỏi ngỏi
đổi nổi phổi thổi chổi cổi hổi lổi mổi rổi xổi
bổn cổn tổn ổn bởn cởn lởn ởn tởn
bởi cởi gởi khởi lởi ngởi phởi rởi vởi xởi
của tủa rủa sủa bủa củi ngủi tủi rủi dủi hủi lủi phủi sủi thủi ủi xủi
bẳng cẳng chẳng đẳng hằng khẳng lẳng nẳng ngẳng nhẳng phẳng thẳng trắng vẳng
ẩm bẩm cẩm dẩm hẩm khẩm lẩm mẩm nhẩm phẩm tẩm thẩm
dẻo đẻo hẻo kẻo lẻo mẻo nẻo nghẻo nhẻo rẻo trẻo vẻo xẻo
chỉn hỉn lỉn mỉn nghỉn nhỉn tỉn
cửng dửng hửng lửng nửng ngửng rửng sửng thưởng tửng ửng
chưởng hưởng mưởng ngưởng nhưởng thưởng trưởng tưởng xưởng
biển điển hiển khiển nghiển triển
ghẻ ghẻo ghế ghếch nghỉ nghĩ nghểnh
bùa búa bủa chua chúa chùa cua của đùa đua đũa hùa khua lúa lụa lùa mua múa mùa rùa rủa sua sủa thua tua túa tủa ùa úa vua xua
bụi búi bùi chui chúi chùi chũi cúi củi cũi cùi dụi dủi đùi đui hủi húi hùi khui lùi lúi lụi lủi mùi múi mũi núi nùi ngùi phủi rùi rúi rủi sủi sùi súi túi tủi tụi thúi thui thủi trũi trùi ủi úi ùi vui xui xúi xùi xủi
bưng bừng bửng chứng chừng cứng cưng cừng dừng đứng dựng đừng gừng hứng hừng hửng khứng khừng lưng lừng lửng mừng mưng ngưng ngừng ngửng những nhừng phừng rừng rưng sưng sừng sửng từng tưng tứng thừng trứng trưng ưng ứng ửng vững vưng xứng xưng
bển hển kẻn lẻn nghẻn tẻn xẻn
bỉnh chỉnh đỉnh hỉnh lỉnh nhỉnh phỉnh rỉnh sỉnh tỉnh thỉnh vỉnh
bỏn cỏn dỏn đỏn gỏn hỏn lỏn mỏn nhỏn rỏn
bỏng cổng đỏng hỏng khỏng lỏng mỏng ngỏng phỏng rỏng sỏng tổng thỏng trỏng
bổng đổng hổng khổng lổng mổng nổng ngổng nhổng phổng rổng sổng thổng trổng
ủng bủng củng chủng đủng hủng khủng lủng mủng nủng ngủng nhủng phủng rủng sủng tủng thủng trủng vủng xủng
gương gượng khương vôn vốn ồn ổn
ăng ẳng băng bằng bẳng căng cẳng chăng chẳng chằng dăng dằng đăng đẳng đằng găng gắng hăng hằng hẳng khăng khẳng lăng lắng lằng lẳng măng mắng năng nắng nặng nằng ngăng nhăng nhắng nhằng phẳng răng rằng săng sắng tăng tặng thăng thắng thẳng thằng trăng trắng văng vắng vằng vẳng xăng xằng
bôn bốn bồn bổn bộn côn cốn cồn cổn cộn chôn chốn chồn chộn dồn đôn đốn đồn độn hôn hốn hồn hỗn khôn khốn lôn lốn lồn lộn môn nôn ngôn nhôn nhốn nhồn nhộn rôn rốn rồn rộn sôn sốn sồn tôn tốn tồn tổn trộn thôn thốn trôn trốn trồn vốn vôn xôn xốn xồn ồn ổn phôn phồn
bơi bới bời bởi cơi cới cời cởi chơi chới chời dơi dới dời đợi đời đới gơi gời gởi hơi hới hời hợi khơi khởi lơi lời lới lợi mới mời mơi nơi nới ngơi ngời nhơi phơi phới rơi rới rời rợi sơi sới sợi tơi tới tời thời thơi trời vơi với vời xơi ơi ới ời
bơn bớn bờn bởn bợn cơn cớn cờn cởn cợn chơn chớn chờn dơn dớn dờn dợn đơn đớn đờn đợn hơn hớn hờn hợn lơn lớn lờn lởn lợn mơn mớn mờn nơn nhờn nhơn nhởn rơn rớn rờn rợn sơn sớn sờn sợn tơn tớn tờn tởn tợn thơn thớn thờn trơn trớn trợn vơn vớn vờn vợn xơn xớn xờn ơn ớn ởn
bương bướng bường bưởng cương cường chương chướng chường chưởng dương dướng dường dưỡng đương đường gương gượng hương hướng hường hưởng khương lương lướng lường lượng mương mường nương nướng nường ngưỡng ngượng nhương nhướng nhường nhượng phương phướng phường phượng rương rường sương sướng sường tương tướng tường tượng tưởng thương thướng thường thượng thưởng trương trướng trường trưởng trượng ương ướng ường vương vướng vường vượng xương xướng xưởng
gam phôi phối phổi phầu phẫu riêng riên riền giữ giũ giũa nỗi hãy cãi
""".split()

EXCLUDED_SYLLABLES = {
    "nư", "gô", "sê", "sêm", "sý", "sáy", "dáy", "sưởn", "xõa",
    "bim", "him", "mim", "nim", "vim",
}


def find_tone_index(rime: str) -> int:
    """New-style Vietnamese tone placement index within `rime`."""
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

    def add_pair(onset: str, rime: str, tones: tuple[int, ...]) -> None:
        for tone in tones:
            word = apply_tone(onset, rime, tone)
            if word not in EXCLUDED_SYLLABLES:
                syllables.add(word)

    for rime, onsets in TIER1_BACK.items():
        for onset in onsets:
            add_pair(onset, rime, FIVE_TONES)

    for rime, onsets in TIER1_FRONT.items():
        for onset in onsets:
            add_pair(onset, rime, FIVE_TONES)

    for rime, onsets in TIER2_BACK.items():
        for onset in onsets:
            add_pair(onset, rime, FOUR_TONES)

    for rime, onsets in TIER2_FRONT.items():
        for onset in onsets:
            add_pair(onset, rime, FOUR_TONES)

    for rime, onsets in STOP_RIMES.items():
        for onset in onsets:
            add_pair(onset, rime, STOP_TONES)

    for rime in GH_OPEN:
        add_pair("gh", rime, FIVE_TONES)
    for rime in NGH_OPEN:
        add_pair("ngh", rime, FIVE_TONES)

    for rime in QU_STOP:
        add_pair("qu", rime, STOP_TONES)
    for rime in QU_OPEN:
        add_pair("qu", rime, FIVE_TONES)

    for rime in GI_STOP:
        add_pair("gi", rime, STOP_TONES)
    for rime in GI_OPEN:
        add_pair("gi", rime, FIVE_TONES)

    for word in ATTESTED_SYLLABLES:
        if word not in EXCLUDED_SYLLABLES:
            syllables.add(word)

    return sorted(syllables, key=lambda s: s.encode("utf-8"))


REQUIRED_VIETNAMESE = [
    # New-style tone placement
    "hoà", "hoè", "thuý", "uỷ", "toà", "loè", "huỷ", "oà", "oè", "thuỷ", "tuỳ", "nguỵ",
    # qu- and gi-
    "quà", "quá", "quý", "quên", "quyền", "quyển", "quỷ", "quốc", "quỳnh", "quơ", "quở", "quăng", "quặc", "quỹ",
    "gì", "gỉ", "gín", "già", "giá", "giả", "gió", "giờ", "giữ", "giữa", "giường", "giêng", "giếng", "giết",
    # Centering diphthongs & shaped vowels
    "được", "người", "tưởng", "việt", "tiếng", "yêu", "muốn", "chuyển", "hoặc", "xuân", "huế",
    "gửi", "lửa", "cứu", "bữa", "hươu", "rượu", "bướu", "khướu", "nhuộm", "chuột", "uống", "vuông",
    "chiều", "nhiều", "thiếu", "hiểu", "tiêu", "kiến", "tiền", "nghĩa", "nghiệp", "nghiêng", "nguyễn",
    # Open 2-vowel & 3-vowel & coda
    "mái", "báo", "múa", "núi", "nói", "toán", "hoàng", "loét", "huỳnh", "suýt",
    "ngoài", "xoáy", "ngoèo", "khuỷu", "khuya", "ngoằn", "nguệch", "ngoạc", "khuếch", "khuâng",
    # Special & loanwords
    "xoong", "boong", "coóng", "buýt", "tuýt", "tuýp", "moọc", "soọc", "pin", "pô",
    # Nga-tone everyday words
    "chữ", "chữa", "chỗ", "cũ", "cũng", "cỡ", "cõi", "cưỡi", "cưỡng", "kỹ", "kẽ", "khẽ",
    "phũ", "phẫu", "quãng", "sẵn", "sữa", "sẽ", "sĩ", "sỹ", "tĩnh", "trễ", "trữ", "xã", "xoã",
    "vẫn", "vững", "mỗi", "lỗi", "nỗi", "bỗng", "dễ", "lẽ", "mãi", "nữa", "những", "nghĩ",
    # Everyday prose & all onsets
    "xin", "chào", "không", "phải", "trường", "đường", "nước", "bước", "cười", "mười",
    "nghỉ", "lý", "mỹ", "tỷ", "vỹ", "hy",
    "ghế", "ghi", "ghét", "ghềnh", "kẻng", "xẻng", "béc", "khẹc",
    "doanh", "doạ", "doãn", "đoá", "đoàn", "noãn", "goá", "thuở", "huơ",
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
    "tươ", "sươ", "đươ", "sưởn", "tuo", "tie", "vie", "hoàa",
]


def self_check(syllables: list[str]) -> None:
    syl_set = set(syllables)
    assert 5000 <= len(syllables) <= 7500, f"Expected 5000..=7500 syllables, got {len(syllables)}"
    assert len(REQUIRED_VIETNAMESE) >= 150, f"Need >=150 test words, got {len(REQUIRED_VIETNAMESE)}"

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
