//! What is drawn for a letter the game's font does not have (T10-169).
//!
//! The original draws nothing for such a letter (glyph 0 is blank) and keeps its place as a gap. That is right for its own
//! texts, which the fonts were made for, but a player's name or a chat line comes in any script: a name in Greek or a letter
//! a font lacks (`Ё`, `Ś`, `Ő`) would leave holes. Here such a letter is drawn as the plain letter it stands for, and one with
//! none (a Chinese name) as a question mark. **Stand-in:** the original has no such step.

/// Pairs of a letter and the letter drawn for it where the font has none: the letter under an accent, the Latin letters a
/// Greek name is written with, the Cyrillic letters other Cyrillic ones stand in for, the quotes and dashes of a word
/// processor. Spaces are not in it ([`stand_in`] takes them as they are).
const PAIRS: &str = "\
    `'«\"´'·.»\"ÀAÁAÂAÃAÄAÅAÆAÇCÈEÉEÊEËEÌIÍIÎIÏIÐDÑNÒOÓOÔOÕOÖO\
    ×xØOÙUÚUÛUÜUÝYÞTßsàaáaâaãaäaåaæaçcèeéeêeëeìiíiîiïiðdñnòoóo\
    ôoõoöoøoùuúuûuüuýyþtÿyĀAāaĂAăaĄAąaĆCćcĈCĉcĊCċcČCčcĎDďdĐD\
    đdĒEēeĔEĕeĖEėeĘEęeĚEěeĜGĝgĞGğgĠGġgĢGģgĤHĥhĦHħhĨIĩiĪIīiĬI\
    ĭiĮIįiİIıiĴJĵjĶKķkĸkĹLĺlĻLļlĽLľlŁLłlŃNńnŅNņnŇNňnŉnŊNŋnŌO\
    ōoŎOŏoŐOőoŒOœoŔRŕrŖRŗrŘRřrŚSśsŜSŝsŞSşsŠSšsŢTţtŤTťtŦTŧtŨU\
    ũuŪUūuŬUŭuŮUůuŰUűuŲUųuŴWŵwŶYŷyŸYŹZźzŻZżzŽZžzſsƎEƏEƒfƠOơo\
    ƯUưuǍAǎaǏIǐiǑOǒoǓUǔuǕUǖuǗUǘuǙUǚuǛUǜuǞAǟaǠAǡaǦGǧgǨKǩkǪOǫo\
    ǬOǭoǰjǴGǵgǸNǹnǺAǻaȀAȁaȂAȃaȄEȅeȆEȇeȈIȉiȊIȋiȌOȍoȎOȏoȐRȑrȒR\
    ȓrȔUȕuȖUȗuȘSșsȚTțtȞHȟhȦAȧaȨEȩeȪOȫoȬOȭoȮOȯoȰOȱoȲYȳyəeʼ'ΆA\
    ΈEΉIΊIΌOΎYΏOΐiΑAΒVΓGΔDΕEΖZΗIΘTΙIΚKΛLΜMΝNΞXΟOΠPΡRΣSΤTΥYΦF\
    ΧCΨPΩOΪIΫYάaέeήiίiΰyαaβvγgδdεeζzηiθtιiκkλlμmνnξxοoπpρrςs\
    σsτtυyφfχcψpωoϊiϋyόoύyώoЀЕЁЕЂДЃГЄЕЅSІIЇIЈJЉЛЊНЋЧЌКЍИЎУЏЦ\
    ЪЬъьѐеёеђдѓгєеѕsіiїiјjљлњнћчќкѝиўуџцҐГґгӀIḀAḁaḂBḃbḄBḅbḆB\
    ḇbḈCḉcḊDḋdḌDḍdḎDḏdḐDḑdḒDḓdḔEḕeḖEḗeḘEḙeḚEḛeḜEḝeḞFḟfḠGḡgḢH\
    ḣhḤHḥhḦHḧhḨHḩhḪHḫhḬIḭiḮIḯiḰKḱkḲKḳkḴKḵkḶLḷlḸLḹlḺLḻlḼLḽlḾM\
    ḿmṀMṁmṂMṃmṄNṅnṆNṇnṈNṉnṊNṋnṌOṍoṎOṏoṐOṑoṒOṓoṔPṕpṖPṗpṘRṙrṚR\
    ṛrṜRṝrṞRṟrṠSṡsṢSṣsṤSṥsṦSṧsṨSṩsṪTṫtṬTṭtṮTṯtṰTṱtṲUṳuṴUṵuṶU\
    ṷuṸUṹuṺUṻuṼVṽvṾVṿvẀWẁwẂWẃwẄWẅwẆWẇwẈWẉwẊXẋxẌXẍxẎYẏyẐZẑzẒZ\
    ẓzẔZẕzẖhẗtẘwẙyẞSẠAạaẢAảaẤAấaẦAầaẨAẩaẪAẫaẬAậaẮAắaẰAằaẲAẳa\
    ẴAẵaẶAặaẸEẹeẺEẻeẼEẽeẾEếeỀEềeỂEểeỄEễeỆEệeỈIỉiỊIịiỌOọoỎOỏo\
    ỐOốoỒOồoỔOổoỖOỗoỘOộoỚOớoỜOờoỞOởoỠOỡoỢOợoỤUụuỦUủuỨUứuỪUừu\
    ỬUửuỮUữuỰUựuỲYỳyỴYỵyỶYỷyỸYỹyἀaἁaἂaἃaἄaἅaἆaἇaἈAἉAἊAἋAἌAἍA\
    ἎAἏAἐeἑeἒeἓeἔeἕeἘEἙEἚEἛEἜEἝEἠiἡiἢiἣiἤiἥiἦiἧiἨIἩIἪIἫIἬIἭI\
    ἮIἯIἰiἱiἲiἳiἴiἵiἶiἷiἸIἹIἺIἻIἼIἽIἾIἿIὀoὁoὂoὃoὄoὅoὈOὉOὊOὋO\
    ὌOὍOὐyὑyὒyὓyὔyὕyὖyὗyὙYὛYὝYὟYὠoὡoὢoὣoὤoὥoὦoὧoὨOὩOὪOὫOὬOὭO\
    ὮOὯOὰaάaὲeέeὴiήiὶiίiὸoόoὺyύyὼoώoᾀaᾁaᾂaᾃaᾄaᾅaᾆaᾇaᾈAᾉAᾊAᾋA\
    ᾌAᾍAᾎAᾏAᾐiᾑiᾒiᾓiᾔiᾕiᾖiᾗiᾘIᾙIᾚIᾛIᾜIᾝIᾞIᾟIᾠoᾡoᾢoᾣoᾤoᾥoᾦoᾧo\
    ᾨOᾩOᾪOᾫOᾬOᾭOᾮOᾯOᾰaᾱaᾲaᾳaᾴaᾶaᾷaᾸAᾹAᾺAΆAᾼAῂiῃiῄiῆiῇiῈEΈEῊI\
    ΉIῌIῐiῑiῒiΐiῖiῗiῘIῙIῚIΊIῠyῡyῢyΰyῤrῥrῦyῧyῨYῩYῪYΎYῬRῲoῳoῴo\
    ῶoῷoῸOΌOῺOΏOῼO‐-‑-‒-–-—-―-‘'’'‚'‛'“\"”\"„\"‟\"•*….′'″\"‹\"›\"⁄/\
    €E№N−-∕/∙*「\"」\"";

/// The letter to draw for `ch` when the font has no glyph of its own for it, or `None` when nothing stands in for it.
pub(super) fn stand_in(ch: char) -> Option<char> {
    if ch.is_whitespace() {
        return Some(' ');
    }
    // The full-width forms of ASCII that East Asian keyboards type (`！` to `～`).
    if ('\u{FF01}'..='\u{FF5E}').contains(&ch) {
        return char::from_u32(u32::from(ch) - 0xFEE0);
    }
    let mut pairs = PAIRS.chars();
    while let (Some(letter), Some(plain)) = (pairs.next(), pairs.next()) {
        if letter == ch {
            return Some(plain);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_stand_in_for_what_they_are_written_with() {
        for (letter, plain) in [
            ('Ё', 'Е'),
            ('ё', 'е'),
            ('Ś', 'S'),
            ('ż', 'z'),
            ('Ő', 'O'),
            ('ğ', 'g'),
            ('ø', 'o'),
            ('ł', 'l'),
            ('Σ', 'S'),
            ('ώ', 'o'),
            ('\u{2019}', '\''),
            ('\u{201C}', '"'),
            ('\u{2013}', '-'),
            ('\u{00A0}', ' '),
            ('\u{3000}', ' '),
            ('Ａ', 'A'),
            ('！', '!'),
        ] {
            assert_eq!(stand_in(letter), Some(plain), "{letter}");
        }
        for none in ['字', 'あ', '한', 'A', '?', '\u{200D}'] {
            assert_eq!(stand_in(none), None, "{none}");
        }
    }

    /// T10-200: what the keyboard on the screen offers is drawn in a name whatever the font has.
    #[test]
    fn every_form_the_keyboard_offers_has_a_letter_to_stand_in() {
        for letter in ('a'..='z').chain('A'..='Z').chain('А'..='я') {
            for form in crate::touch_keyboard::forms(letter) {
                assert!(stand_in(form).is_some(), "{form}");
            }
        }
    }

    #[test]
    fn what_stands_in_is_always_one_plain_letter() {
        // No pair is cut in two, and nothing stands in for itself or for a space.
        assert_eq!(PAIRS.chars().count() % 2, 0);
        let mut pairs = PAIRS.chars();
        while let (Some(letter), Some(plain)) = (pairs.next(), pairs.next()) {
            assert_ne!(letter, plain);
            assert!(!letter.is_whitespace(), "{letter:?}");
            assert!(!plain.is_control(), "{plain:?}");
        }
    }
}
