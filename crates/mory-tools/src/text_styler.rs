//! Text Styler (docs/tools/text-styler.md): plain text restyled with Unicode
//! — look-alike letters, combining marks, mojibake, other scripts, codes.
//!
//! Every preset is a pure function of the text, the intensity (0–100: how
//! much of it is distorted) and a seed: the same input gives the same output,
//! "Reroll" just changes the seed. Presets that only have Latin letter forms
//! (fraktur, runes, upside down…) transliterate Cyrillic first unless told
//! not to (`Latin`).
//!
//! `render` draws styled text into a PNG (transparent or on a colour) with
//! the system fonts, falling back font by font for runes, Ethiopic, math
//! letters and the rest, as the window does.

use std::path::Path;
use std::sync::{Arc, OnceLock};

use mory_core::{MoryError, MoryResult};
use resvg::{tiny_skia, usvg};
use serde::{Deserialize, Serialize};

use crate::imageio;

/// Longer texts are refused: every preset is shown live.
pub const MAX_CHARS: usize = 20_000;

/// A style and how it behaves.
#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Preset {
    pub id: &'static str,
    /// UI group: examples, glitch, scripts, fancy, twists, marks, symbols, codes.
    pub group: &'static str,
    /// Transliterates Cyrillic into Latin by default.
    pub latin: bool,
    /// The intensity changes the result.
    pub tunable: bool,
    /// The seed changes the result.
    pub random: bool,
}

const fn p(id: &'static str, group: &'static str, latin: bool, tunable: bool, random: bool) -> Preset {
    Preset { id, group, latin, tunable, random }
}

/// In display order.
pub const PRESETS: &[Preset] = &[
    // The author's examples.
    p("sigil", "examples", true, true, true),
    p("tilde", "examples", false, false, false),
    p("cursed", "examples", false, true, true),
    p("doom", "examples", false, true, true),
    // Broken text, as in the screenshot.
    p("mojibake-latin", "glitch", false, false, false),
    p("mojibake-cyrillic", "glitch", false, false, false),
    p("mojibake-japanese", "glitch", false, false, false),
    p("corrupt", "glitch", false, true, true),
    p("zalgo", "glitch", false, true, true),
    p("chaos", "glitch", false, true, true),
    p("equation", "glitch", false, false, true),
    p("chant", "glitch", true, true, true),
    // Look-alikes from other writing systems.
    p("syllabic", "scripts", true, true, true),
    p("cjk", "scripts", true, false, false),
    p("ethiopic", "scripts", true, false, false),
    p("greek", "scripts", true, false, false),
    p("ogham", "scripts", true, false, false),
    p("runic", "scripts", true, false, false),
    // Unicode letter forms.
    p("fraktur", "fancy", true, false, false),
    p("script", "fancy", true, false, false),
    p("double-struck", "fancy", true, false, false),
    p("monospace", "fancy", true, false, false),
    p("bold", "fancy", true, false, false),
    p("circled", "fancy", true, false, false),
    p("squared", "fancy", true, false, false),
    p("negative", "fancy", true, false, false),
    p("fullwidth", "fancy", true, false, false),
    p("small-caps", "fancy", true, false, false),
    // Rearranged or recased.
    p("witch-house", "twists", false, true, true),
    p("cyber", "twists", true, true, true),
    p("vaporwave", "twists", true, true, true),
    p("upside-down", "twists", true, false, false),
    p("mirror", "twists", true, false, false),
    p("leet", "twists", true, true, true),
    p("scramble", "twists", false, true, true),
    p("sponge", "twists", false, true, true),
    // A mark on every letter.
    p("overline", "marks", false, false, false),
    p("underline", "marks", false, false, false),
    p("strike", "marks", false, false, false),
    p("slashed", "marks", false, false, false),
    // Symbols, not letters: in place of look-alike letters, after words, around the line.
    p("symbol-letters", "symbols", false, true, true),
    p("word-ends", "symbols", false, true, true),
    p("frames", "symbols", false, false, true),
    // Real encodings.
    p("braille", "codes", false, false, false),
    p("morse", "codes", false, false, false),
    p("binary", "codes", false, false, false),
];

/// Cyrillic → Latin before styling.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Latin {
    /// As the preset prefers.
    #[default]
    Auto,
    Always,
    Never,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TextParams {
    /// 0–100.
    pub intensity: u8,
    pub seed: u32,
    pub latin: Latin,
}

impl Default for TextParams {
    fn default() -> Self {
        Self { intensity: 50, seed: 1, latin: Latin::Auto }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Styled {
    pub id: &'static str,
    pub text: String,
}

// ---- randomness ------------------------------------------------------------------------

/// SplitMix64: small, fast, the same on every machine.
struct Rng(u64);

impl Rng {
    fn new(seed: u32, preset: &str) -> Rng {
        let salt = preset
            .bytes()
            .fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
        Rng(u64::from(seed) ^ salt)
    }

    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }

    fn chance(&mut self, p: f32) -> bool {
        let unit = (self.next() >> 40) as f32 / (1u64 << 24) as f32;
        unit < p
    }

    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len())]
    }
}

// ---- helpers ---------------------------------------------------------------------------

/// Russian and Ukrainian letters in Latin, lower case.
fn translit_lower(c: char) -> Option<&'static str> {
    Some(match c {
        'а' => "a",
        'б' => "b",
        'в' => "v",
        'г' => "g",
        'ґ' => "g",
        'д' => "d",
        'е' => "e",
        'ё' => "yo",
        'є' => "ye",
        'ж' => "zh",
        'з' => "z",
        'и' => "i",
        'і' => "i",
        'ї' => "yi",
        'й' => "y",
        'к' => "k",
        'л' => "l",
        'м' => "m",
        'н' => "n",
        'о' => "o",
        'п' => "p",
        'р' => "r",
        'с' => "s",
        'т' => "t",
        'у' => "u",
        'ф' => "f",
        'х' => "x",
        'ц' => "ts",
        'ч' => "ch",
        'ш' => "sh",
        'щ' => "sch",
        'ъ' => "",
        'ы' => "y",
        'ь' => "",
        'э' => "e",
        'ю' => "yu",
        'я' => "ya",
        _ => return None,
    })
}

pub fn translit(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        let lower = c.to_lowercase().next().unwrap_or(c);
        match translit_lower(lower) {
            Some(latin) if lower != c => {
                let mut chars = latin.chars();
                if let Some(first) = chars.next() {
                    out.extend(first.to_uppercase());
                    out.push_str(chars.as_str());
                }
            }
            Some(latin) => out.push_str(latin),
            None => out.push(c),
        }
    }
    out
}

/// Look-alike table: a letter and the glyphs that may stand for it.
type Table = &'static [(char, &'static [&'static str])];

fn lookup(table: Table, c: char) -> Option<&'static [&'static str]> {
    table.iter().find(|(k, _)| *k == c).map(|(_, v)| *v)
}

/// Each letter in the table swapped for one of its look-alikes with
/// probability `p`; the case of the source letter is dropped.
fn swap(text: &str, table: Table, rng: &mut Rng, p: f32) -> String {
    let mut out = String::with_capacity(text.len() * 2);
    for c in text.chars() {
        let lower = c.to_lowercase().next().unwrap_or(c);
        match lookup(table, lower) {
            Some(glyphs) if rng.chance(p) => out.push_str(rng.pick(glyphs)),
            _ => out.push(c),
        }
    }
    out
}

/// A fixed letter → glyph map (first entry of each), keeping other characters.
fn map(text: &str, table: Table) -> String {
    text.chars()
        .map(|c| {
            let lower = c.to_lowercase().next().unwrap_or(c);
            lookup(table, lower).map_or_else(|| c.to_string(), |g| g[0].to_string())
        })
        .collect()
}

/// Latin letters (and digits) moved into a Unicode alphabet at `upper` /
/// `lower` / `digit` offsets; `holes` are letters that live elsewhere.
fn alphabet(
    text: &str,
    upper: u32,
    lower: Option<u32>,
    digit: Option<u32>,
    holes: &[(char, char)],
) -> String {
    text.chars()
        .map(|c| {
            if let Some((_, h)) = holes.iter().find(|(k, _)| *k == c) {
                return *h;
            }
            let shifted = match c {
                'A'..='Z' => Some(upper + (c as u32 - 'A' as u32)),
                'a'..='z' => {
                    Some(lower.map_or(upper + (c as u32 - 'a' as u32), |l| l + (c as u32 - 'a' as u32)))
                }
                '0'..='9' => digit.map(|d| d + (c as u32 - '0' as u32)),
                _ => None,
            };
            shifted.and_then(char::from_u32).unwrap_or(c)
        })
        .collect()
}

/// `mark` after every character; spaces too when `on_spaces`, else each
/// space becomes `space`.
fn marks(text: &str, mark: char, on_spaces: bool, space: &str) -> String {
    let mut out = String::with_capacity(text.len() * 3);
    for c in text.chars() {
        if c.is_whitespace() && !on_spaces {
            out.push_str(if c == ' ' { space } else { " " });
            continue;
        }
        out.push(c);
        if !c.is_whitespace() || on_spaces {
            out.push(mark);
        }
    }
    out
}

fn upper(text: &str) -> String {
    text.to_uppercase()
}

fn lower(text: &str) -> String {
    text.to_lowercase()
}

// ---- tables ----------------------------------------------------------------------------

const SIGIL: Table = &[
    ('a', &["⍺", "α", "⍶", "ą"]),
    ('b', &["ƀ", "ɓ", "b"]),
    ('c', &["¢", "ç", "ↄ"]),
    ('d', &["ɖ", "đ", "∂"]),
    ('e', &["ℯ", "ε", "∊", "ɇ"]),
    ('f', &["ƒ", "ʄ"]),
    ('g', &["ɠ", "ğ", "ɡ"]),
    ('h', &["ɦ", "ħ", "ℏ"]),
    ('i', &["ɪ", "ι", "⍳", "ɨ"]),
    ('j', &["ʝ", "ɉ"]),
    ('k', &["ƙ", "ĸ", "k"]),
    ('l', &["ł", "ℓ", "ɭ"]),
    ('m', &["ɱ", "₥"]),
    ('n', &["ɲ", "ŋ", "ƞ"]),
    ('o', &["⍥", "ø", "⊙", "σ", "⍜"]),
    ('p', &["ρ", "ƥ", "℘"]),
    ('q', &["ʠ", "q"]),
    ('r', &["ɼ", "ɾ", "ř"]),
    ('s', &["ʂ", "§", "ś", "s"]),
    ('t', &["†", "ţ", "ŧ"]),
    ('u', &["µ", "ʊ", "ų"]),
    ('v', &["ʋ", "ν", "v"]),
    ('w', &["ω", "ɯ", "⍵"]),
    ('x', &["χ", "×", "x"]),
    ('y', &["ɣ", "¥", "ʏ"]),
    ('z', &["ʐ", "ƶ", "ʑ"]),
];

/// Symbols (no letters) that pass for a letter: ☾ for C, ⊙ for O, † for T.
/// Latin and Cyrillic both, so the style needs no transliteration.
const SYMBOL_LETTERS: Table = &[
    ('a', &["△", "∆", "∀", "⍲"]),
    ('b', &["♭"]),
    ('c', &["☾", "⊂", "©"]),
    ('d', &["◗", "∂"]),
    ('e', &["∈", "€", "∊"]),
    ('f', &["⨍"]),
    ('g', &["❡", "₲"]),
    ('h', &["♄", "ℏ", "♓"]),
    ('i', &["!", "¡", "|"]),
    ('j', &["⌡"]),
    ('k', &["₭"]),
    ('l', &["⌊", "∟", "£"]),
    ('m', &["♏", "₥"]),
    ('n', &["∩", "₦"]),
    ('o', &["⊙", "◎", "☯", "○", "❂", "⊗", "⊕"]),
    ('p', &["℗", "♇", "₱"]),
    ('q', &["℺"]),
    ('r', &["®", "℞"]),
    ('s', &["§", "$", "∫"]),
    ('t', &["†", "✝", "⊤", "☨", "⸸", "₮"]),
    ('u', &["∪", "⊔", "⋃"]),
    ('v', &["√", "✓", "∨", "▽"]),
    ('w', &["₩", "⍵"]),
    ('x', &["✗", "✘", "☓", "✕", "⨯"]),
    ('y', &["¥", "⅄"]),
    ('z', &["ℤ"]),
    ('а', &["△", "∆", "∀", "⍲"]),
    ('б', &["6"]),
    ('в', &["♭"]),
    ('г', &["⌈"]),
    ('д', &["∆"]),
    ('е', &["∈", "€", "∊"]),
    ('ж', &["⋇", "※"]),
    ('з', &["3"]),
    ('к', &["₭"]),
    ('л', &["∧", "⋀"]),
    ('м', &["♏", "₥"]),
    ('н', &["♓", "╫"]),
    ('о', &["⊙", "◎", "☯", "○", "❂", "⊗", "⊕"]),
    ('п', &["∏", "⊓", "∩"]),
    ('р', &["℗", "♇", "₱"]),
    ('с', &["☾", "⊂", "©"]),
    ('т', &["†", "✝", "⊤", "☨", "⸸", "₮"]),
    ('у', &["¥"]),
    ('ф', &["⌽", "⏀"]),
    ('х', &["✗", "✘", "☓", "✕", "⨯"]),
    ('ч', &["4"]),
    ('ш', &["⧢"]),
    ('э', &["∋"]),
];

/// A symbol to put right after a word.
const WORD_ENDS: &[&str] = &[
    "✧",
    "✦",
    "★",
    "☆",
    "✩",
    "✶",
    "✮",
    "⋆",
    "⋆˚",
    "˚⊹",
    "✧･ﾟ",
    "⊹",
    "☾",
    "☽",
    "☼",
    "☁",
    "❄",
    "☄",
    "♡",
    "♥",
    "❥",
    "❦",
    "✿",
    "❀",
    "⚡",
    "☠",
    "⛧",
    "⸸",
    "✞",
    "†",
    "♱",
    "∞",
    "⁂",
    "※",
    "⚔",
    "☯",
    "♛",
    "♪",
    "♫",
    "⌁",
    "⟡",
];

/// What goes around a line: before, after.
const FRAMES: &[(&str, &str)] = &[
    ("꧁", "꧂"),
    ("꧁༺ ", " ༻꧂"),
    ("༺ ", " ༻"),
    ("★彡 ", " 彡★"),
    ("⋆｡°✩ ", " ✩°｡⋆"),
    ("✧･ﾟ: ", " :･ﾟ✧"),
    ("☾ ", " ☽"),
    ("⛧ ", " ⛧"),
    ("⸸ ", " ⸸"),
    ("✞ ", " ✞"),
    ("【", "】"),
    ("『", "』"),
    ("✿ ", " ✿"),
    ("⚡ ", " ⚡"),
    ("•°¯`•• ", " ••´¯°•"),
    ("▄︻デ ", " ══━一"),
    ("(っ◔◡◔)っ ♥ ", " ♥"),
];

const SIGIL_MARKS: &[&str] = &["⌁", "⊗", "⍾", "⌖", "⎈", "⌘", "⋄", "∷", "⟡", "⌬", "⏣", "⍟", "✶", "☍"];

const CURSED: Table = &[
    ('а', &["â", "ä", "à"]),
    ('в', &["ß"]),
    ('г', &["ğ"]),
    ('д', &["đ"]),
    ('е', &["ę", "ë", "ē"]),
    ('з', &["з", "ʒ"]),
    ('и', &["î", "ï"]),
    ('й', &["ĭ"]),
    ('к', &["к", "ќ"]),
    ('л', &["ł"]),
    ('н', &["н", "ң"]),
    ('о', &["ø", "ö"]),
    ('п', &["п", "π"]),
    ('р', &["я", "ρ"]),
    ('с', &["c", "¢"]),
    ('т', &["†", "ţ"]),
    ('у', &["µ", "ў"]),
    ('ф', &["ɸ"]),
    ('х', &["x"]),
    ('ч', &["ҷ"]),
    ('ш', &["ɯ"]),
    ('э', &["є"]),
    ('я', &["ʁ"]),
    ('a', &["â", "ä"]),
    ('c', &["ç"]),
    ('d', &["đ"]),
    ('e', &["ę", "ë"]),
    ('g', &["ğ"]),
    ('i', &["î", "ï"]),
    ('l', &["ł"]),
    ('n', &["ñ"]),
    ('o', &["ø", "ö"]),
    ('r', &["я"]),
    ('s', &["ß", "š"]),
    ('t', &["†"]),
    ('u', &["µ", "ü"]),
    ('y', &["ÿ"]),
    ('z', &["ž"]),
];

const DOOM: Table = &[
    ('о', &["Ø"]),
    ('а', &["∆", "Δ"]),
    ('е', &["Є", "≡"]),
    ('в', &["B"]),
    ('л', &["Λ"]),
    ('п', &["Π"]),
    ('э', &["Є"]),
    ('o', &["Ø"]),
    ('a', &["∆", "Δ"]),
    ('e', &["Є", "≡"]),
    ('n', &["И"]),
    ('r', &["Я"]),
    ('s', &["Ƨ"]),
];

const SYLLABIC: Table = &[
    ('a', &["ᗩ"]),
    ('b', &["ᗷ"]),
    ('c', &["ᑕ"]),
    ('d', &["ᗪ"]),
    ('e', &["ᕮ"]),
    ('f', &["ᖴ"]),
    ('g', &["ᘜ"]),
    ('h', &["ᕼ"]),
    ('i', &["ᓰ"]),
    ('j', &["ᒍ"]),
    ('k', &["ᖽᐸ"]),
    ('l', &["ᒪ"]),
    ('m', &["ᗰ"]),
    ('n', &["ᑎ"]),
    ('o', &["ᗝ"]),
    ('p', &["ᑭ"]),
    ('q', &["ᑫ"]),
    ('r', &["ᖇ"]),
    ('s', &["ᔕ"]),
    ('t', &["ᖶ"]),
    ('u', &["ᑌ"]),
    ('v', &["ᐯ"]),
    ('w', &["ᗯ"]),
    ('x', &["᙭"]),
    ('y', &["ᖻ"]),
    ('z', &["ᘔ"]),
];

const SYLLABIC_DOTS: &[&str] = &["ᐧ", "ᐨ", "ᐟ", "ᐠ", "ᐩ", "᐀"];

const CJK: Table = &[
    ('a', &["卂"]),
    ('b', &["乃"]),
    ('c', &["匚"]),
    ('d', &["ᗪ"]),
    ('e', &["乇"]),
    ('f', &["千"]),
    ('g', &["Ꮆ"]),
    ('h', &["卄"]),
    ('i', &["丨"]),
    ('j', &["ﾌ"]),
    ('k', &["Ҝ"]),
    ('l', &["ㄥ"]),
    ('m', &["爪"]),
    ('n', &["几"]),
    ('o', &["ㄖ"]),
    ('p', &["卩"]),
    ('q', &["Ɋ"]),
    ('r', &["尺"]),
    ('s', &["丂"]),
    ('t', &["ㄒ"]),
    ('u', &["ㄩ"]),
    ('v', &["ᐯ"]),
    ('w', &["山"]),
    ('x', &["乂"]),
    ('y', &["ㄚ"]),
    ('z', &["乙"]),
];

const ETHIOPIC: Table = &[
    ('a', &["ል"]),
    ('b', &["ጌ"]),
    ('c', &["ር"]),
    ('d', &["ዕ"]),
    ('e', &["ቿ"]),
    ('f', &["ቻ"]),
    ('g', &["ኗ"]),
    ('h', &["ዘ"]),
    ('i', &["ጎ"]),
    ('j', &["ጋ"]),
    ('k', &["ጕ"]),
    ('l', &["ረ"]),
    ('m', &["ጠ"]),
    ('n', &["ክ"]),
    ('o', &["ዐ"]),
    ('p', &["የ"]),
    ('q', &["ዒ"]),
    ('r', &["ዪ"]),
    ('s', &["ነ"]),
    ('t', &["ፕ"]),
    ('u', &["ሁ"]),
    ('v', &["ሀ"]),
    ('w', &["ሠ"]),
    ('x', &["ሸ"]),
    ('y', &["ሃ"]),
    ('z', &["ጊ"]),
];

const GREEK: Table = &[
    ('a', &["α"]),
    ('b', &["β"]),
    ('c', &["ς"]),
    ('d', &["δ"]),
    ('e', &["ε"]),
    ('f', &["ϝ"]),
    ('g', &["ɣ"]),
    ('h', &["η"]),
    ('i', &["ι"]),
    ('j', &["ϳ"]),
    ('k', &["κ"]),
    ('l', &["λ"]),
    ('m', &["μ"]),
    ('n', &["π"]),
    ('o', &["σ"]),
    ('p', &["ρ"]),
    ('q', &["φ"]),
    ('r', &["г"]),
    ('s', &["ѕ"]),
    ('t', &["τ"]),
    ('u', &["υ"]),
    ('v', &["ν"]),
    ('w', &["ω"]),
    ('x', &["χ"]),
    ('y', &["γ"]),
    ('z', &["ζ"]),
];

/// Ogham (Irish), by sound; `ng` is one letter.
const OGHAM: Table = &[
    ('b', &["ᚁ"]),
    ('l', &["ᚂ"]),
    ('f', &["ᚃ"]),
    ('v', &["ᚃ"]),
    ('w', &["ᚃ"]),
    ('s', &["ᚄ"]),
    ('n', &["ᚅ"]),
    ('h', &["ᚆ"]),
    ('d', &["ᚇ"]),
    ('t', &["ᚈ"]),
    ('c', &["ᚉ"]),
    ('k', &["ᚉ"]),
    ('q', &["ᚊ"]),
    ('m', &["ᚋ"]),
    ('g', &["ᚌ"]),
    ('j', &["ᚌ"]),
    ('z', &["ᚎ"]),
    ('r', &["ᚏ"]),
    ('a', &["ᚐ"]),
    ('o', &["ᚑ"]),
    ('u', &["ᚒ"]),
    ('e', &["ᚓ"]),
    ('i', &["ᚔ"]),
    ('y', &["ᚔ"]),
    ('p', &["ᚚ"]),
    ('x', &["ᚉᚄ"]),
];

/// Elder Futhark, by sound.
const RUNIC: Table = &[
    ('a', &["ᚨ"]),
    ('b', &["ᛒ"]),
    ('c', &["ᚲ"]),
    ('d', &["ᛞ"]),
    ('e', &["ᛖ"]),
    ('f', &["ᚠ"]),
    ('g', &["ᚷ"]),
    ('h', &["ᚺ"]),
    ('i', &["ᛁ"]),
    ('j', &["ᛃ"]),
    ('k', &["ᚲ"]),
    ('l', &["ᛚ"]),
    ('m', &["ᛗ"]),
    ('n', &["ᚾ"]),
    ('o', &["ᛟ"]),
    ('p', &["ᛈ"]),
    ('q', &["ᚲ"]),
    ('r', &["ᚱ"]),
    ('s', &["ᛊ"]),
    ('t', &["ᛏ"]),
    ('u', &["ᚢ"]),
    ('v', &["ᚹ"]),
    ('w', &["ᚹ"]),
    ('x', &["ᚲᛊ"]),
    ('y', &["ᛃ"]),
    ('z', &["ᛉ"]),
];

const SMALL_CAPS: Table = &[
    ('a', &["ᴀ"]),
    ('b', &["ʙ"]),
    ('c', &["ᴄ"]),
    ('d', &["ᴅ"]),
    ('e', &["ᴇ"]),
    ('f', &["ꜰ"]),
    ('g', &["ɢ"]),
    ('h', &["ʜ"]),
    ('i', &["ɪ"]),
    ('j', &["ᴊ"]),
    ('k', &["ᴋ"]),
    ('l', &["ʟ"]),
    ('m', &["ᴍ"]),
    ('n', &["ɴ"]),
    ('o', &["ᴏ"]),
    ('p', &["ᴘ"]),
    ('q', &["ǫ"]),
    ('r', &["ʀ"]),
    ('s', &["ꜱ"]),
    ('t', &["ᴛ"]),
    ('u', &["ᴜ"]),
    ('v', &["ᴠ"]),
    ('w', &["ᴡ"]),
    ('x', &["x"]),
    ('y', &["ʏ"]),
    ('z', &["ᴢ"]),
];

const UPSIDE_DOWN: Table = &[
    ('a', &["ɐ"]),
    ('b', &["q"]),
    ('c', &["ɔ"]),
    ('d', &["p"]),
    ('e', &["ǝ"]),
    ('f', &["ɟ"]),
    ('g', &["ƃ"]),
    ('h', &["ɥ"]),
    ('i', &["ᴉ"]),
    ('j', &["ɾ"]),
    ('k', &["ʞ"]),
    ('l', &["l"]),
    ('m', &["ɯ"]),
    ('n', &["u"]),
    ('o', &["o"]),
    ('p', &["d"]),
    ('q', &["b"]),
    ('r', &["ɹ"]),
    ('s', &["s"]),
    ('t', &["ʇ"]),
    ('u', &["n"]),
    ('v', &["ʌ"]),
    ('w', &["ʍ"]),
    ('x', &["x"]),
    ('y', &["ʎ"]),
    ('z', &["z"]),
    ('.', &["˙"]),
    (',', &["'"]),
    ('\'', &[","]),
    ('!', &["¡"]),
    ('?', &["¿"]),
    ('(', &[")"]),
    (')', &["("]),
    ('[', &["]"]),
    (']', &["["]),
    ('<', &[">"]),
    ('>', &["<"]),
    ('_', &["‾"]),
    ('&', &["⅋"]),
    ('1', &["Ɩ"]),
    ('2', &["ᄅ"]),
    ('3', &["Ɛ"]),
    ('4', &["ㄣ"]),
    ('5', &["ϛ"]),
    ('6', &["9"]),
    ('7', &["ㄥ"]),
    ('9', &["6"]),
];

const MIRROR: Table = &[
    ('a', &["ɒ"]),
    ('b', &["d"]),
    ('c', &["ɔ"]),
    ('d', &["b"]),
    ('e', &["ɘ"]),
    ('f', &["ꟻ"]),
    ('g', &["ǫ"]),
    ('h', &["ʜ"]),
    ('j', &["į"]),
    ('k', &["ʞ"]),
    ('l', &["l"]),
    ('n', &["ᴎ"]),
    ('p', &["q"]),
    ('q', &["p"]),
    ('r', &["ɿ"]),
    ('s', &["ƨ"]),
    ('t', &["ƚ"]),
    ('y', &["γ"]),
    ('z', &["ƹ"]),
    ('(', &[")"]),
    (')', &["("]),
    ('[', &["]"]),
    (']', &["["]),
    ('<', &[">"]),
    ('>', &["<"]),
    ('?', &["⸮"]),
];

const LEET: Table = &[
    ('a', &["4", "/-\\", "@"]),
    ('b', &["8", "|3"]),
    ('c', &["(", "<"]),
    ('d', &["|)", "[)"]),
    ('e', &["3"]),
    ('f', &["|=", "ph"]),
    ('g', &["9", "6"]),
    ('h', &["#", "|-|"]),
    ('i', &["1", "!"]),
    ('j', &["_|"]),
    ('k', &["|<", "|{"]),
    ('l', &["1", "|_"]),
    ('m', &["/\\/\\", "|\\/|"]),
    ('n', &["|\\|", "/\\/"]),
    ('o', &["0", "()"]),
    ('p', &["|*", "|>"]),
    ('q', &["0_", "(,)"]),
    ('r', &["|2", "12"]),
    ('s', &["5", "$"]),
    ('t', &["7", "+"]),
    ('u', &["|_|", "(_)"]),
    ('v', &["\\/"]),
    ('w', &["\\/\\/", "VV"]),
    ('x', &["><", "}{"]),
    ('y', &["`/", "¥"]),
    ('z', &["2", "7_"]),
];

const WITCH: Table = &[
    ('а', &["Λ"]),
    ('е', &["Σ"]),
    ('о', &["Θ", "Ø"]),
    ('и', &["Ͷ"]),
    ('п', &["Π"]),
    ('г', &["Γ"]),
    ('л', &["Λ"]),
    ('ш', &["Ш"]),
    ('a', &["Λ"]),
    ('e', &["Σ"]),
    ('o', &["Θ", "Ø"]),
    ('t', &["Ƭ"]),
    ('n', &["Π"]),
    ('r', &["Я"]),
    ('u', &["Ʊ"]),
    ('w', &["Ш"]),
];

const WITCH_MARKS: &[&str] = &["✝", "†", "‡", "▲", "▼", "▽", "△", "⛧", "☩", "✟"];

const CYBER: Table =
    &[('a', &["Λ"]), ('e', &["Ξ"]), ('o', &["Ø"]), ('i', &["Ɨ"]), ('u', &["Ʉ"]), ('s', &["$"])];

const BRAILLE: Table = &[
    ('a', &["⠁"]),
    ('b', &["⠃"]),
    ('c', &["⠉"]),
    ('d', &["⠙"]),
    ('e', &["⠑"]),
    ('f', &["⠋"]),
    ('g', &["⠛"]),
    ('h', &["⠓"]),
    ('i', &["⠊"]),
    ('j', &["⠚"]),
    ('k', &["⠅"]),
    ('l', &["⠇"]),
    ('m', &["⠍"]),
    ('n', &["⠝"]),
    ('o', &["⠕"]),
    ('p', &["⠏"]),
    ('q', &["⠟"]),
    ('r', &["⠗"]),
    ('s', &["⠎"]),
    ('t', &["⠞"]),
    ('u', &["⠥"]),
    ('v', &["⠧"]),
    ('w', &["⠺"]),
    ('x', &["⠭"]),
    ('y', &["⠽"]),
    ('z', &["⠵"]),
    // Russian Braille.
    ('а', &["⠁"]),
    ('б', &["⠃"]),
    ('в', &["⠺"]),
    ('г', &["⠛"]),
    ('д', &["⠙"]),
    ('е', &["⠑"]),
    ('ё', &["⠡"]),
    ('ж', &["⠚"]),
    ('з', &["⠵"]),
    ('и', &["⠊"]),
    ('й', &["⠯"]),
    ('к', &["⠅"]),
    ('л', &["⠇"]),
    ('м', &["⠍"]),
    ('н', &["⠝"]),
    ('о', &["⠕"]),
    ('п', &["⠏"]),
    ('р', &["⠗"]),
    ('с', &["⠎"]),
    ('т', &["⠞"]),
    ('у', &["⠥"]),
    ('ф', &["⠋"]),
    ('х', &["⠓"]),
    ('ц', &["⠉"]),
    ('ч', &["⠟"]),
    ('ш', &["⠱"]),
    ('щ', &["⠭"]),
    ('ъ', &["⠷"]),
    ('ы', &["⠮"]),
    ('ь', &["⠾"]),
    ('э', &["⠪"]),
    ('ю', &["⠳"]),
    ('я', &["⠫"]),
    ('.', &["⠲"]),
    (',', &["⠂"]),
    ('?', &["⠢"]),
    ('!', &["⠖"]),
    ('-', &["⠤"]),
];

/// Morse, Latin and Russian, as dots and dashes.
const MORSE: Table = &[
    ('a', &[".-"]),
    ('b', &["-..."]),
    ('c', &["-.-."]),
    ('d', &["-.."]),
    ('e', &["."]),
    ('f', &["..-."]),
    ('g', &["--."]),
    ('h', &["...."]),
    ('i', &[".."]),
    ('j', &[".---"]),
    ('k', &["-.-"]),
    ('l', &[".-.."]),
    ('m', &["--"]),
    ('n', &["-."]),
    ('o', &["---"]),
    ('p', &[".--."]),
    ('q', &["--.-"]),
    ('r', &[".-."]),
    ('s', &["..."]),
    ('t', &["-"]),
    ('u', &["..-"]),
    ('v', &["...-"]),
    ('w', &[".--"]),
    ('x', &["-..-"]),
    ('y', &["-.--"]),
    ('z', &["--.."]),
    ('0', &["-----"]),
    ('1', &[".----"]),
    ('2', &["..---"]),
    ('3', &["...--"]),
    ('4', &["....-"]),
    ('5', &["....."]),
    ('6', &["-...."]),
    ('7', &["--..."]),
    ('8', &["---.."]),
    ('9', &["----."]),
    ('а', &[".-"]),
    ('б', &["-..."]),
    ('в', &[".--"]),
    ('г', &["--."]),
    ('д', &["-.."]),
    ('е', &["."]),
    ('ё', &["."]),
    ('ж', &["...-"]),
    ('з', &["--.."]),
    ('и', &[".."]),
    ('й', &[".---"]),
    ('к', &["-.-"]),
    ('л', &[".-.."]),
    ('м', &["--"]),
    ('н', &["-."]),
    ('о', &["---"]),
    ('п', &[".--."]),
    ('р', &[".-."]),
    ('с', &["..."]),
    ('т', &["-"]),
    ('у', &["..-"]),
    ('ф', &["..-."]),
    ('х', &["...."]),
    ('ц', &["-.-."]),
    ('ч', &["---."]),
    ('ш', &["----"]),
    ('щ', &["--.-"]),
    ('ъ', &["--.--"]),
    ('ы', &["-.--"]),
    ('ь', &["-..-"]),
    ('э', &["..-.."]),
    ('ю', &["..--"]),
    ('я', &[".-.-"]),
    ('.', &[".-.-.-"]),
    (',', &["--..--"]),
    ('?', &["..--.."]),
    ('!', &["-.-.--"]),
];

/// Windows-1252 at 0x80–0x9F (None: not assigned).
const CP1252_HIGH: [Option<char>; 32] = [
    Some('€'),
    None,
    Some('‚'),
    Some('ƒ'),
    Some('„'),
    Some('…'),
    Some('†'),
    Some('‡'),
    Some('ˆ'),
    Some('‰'),
    Some('Š'),
    Some('‹'),
    Some('Œ'),
    None,
    Some('Ž'),
    None,
    None,
    Some('‘'),
    Some('’'),
    Some('“'),
    Some('”'),
    Some('•'),
    Some('–'),
    Some('—'),
    Some('˜'),
    Some('™'),
    Some('š'),
    Some('›'),
    Some('œ'),
    None,
    Some('ž'),
    Some('Ÿ'),
];

/// Windows-1251 at 0x80–0xBF.
const CP1251_HIGH: &str = "ЂЃ‚ѓ„…†‡€‰Љ‹ЊЌЋЏђ‘’“”•–—\u{fffd}™љ›њќћџ\u{a0}ЎўЈ¤Ґ¦§Ё©Є«¬\u{ad}®Ї°±Ііґµ¶·ё№є»јЅѕї";

/// Kanji that UTF-8 bytes read as Shift-JIS tend to land on.
const KANJI: &[char] = &[
    '繧', '縺', '譁', '蟄', '怜', '喧', '縺', '鬮', '螟', '荳', '繝', '蜈', '驛', '譛', '邨', '髢', '莨',
    '螳', '逕', '豁',
];

const NOISE: &[&str] = &[
    "&", "→", "@", "$", "¤", "¿", "ᆼ", "ᥰ", "\u{fffd}", "▯", "░", "▒", "ᐩ", "ᓭ", "˚", "°", "~", "^", "¦", "ꜟ",
    "ᵔ", "ϟ", "⸸", "⍉",
];

// ---- presets ---------------------------------------------------------------------------

fn sigil(line: &str, rng: &mut Rng, k: f32) -> String {
    if line.trim().is_empty() {
        return line.to_string();
    }
    let words: Vec<String> = lower(line).split(' ').map(|w| swap(w, SIGIL, rng, 0.3 + 0.6 * k)).collect();
    let mut out = String::new();
    if rng.chance(0.4 + 0.6 * k) {
        out.push_str(rng.pick(SIGIL_MARKS));
        out.push(' ');
    }
    for (i, w) in words.iter().enumerate() {
        if i > 0 {
            if rng.chance(0.5 * k) {
                out.push(' ');
                out.push_str(rng.pick(SIGIL_MARKS));
            }
            out.push(' ');
        }
        out.push_str(w);
    }
    if rng.chance(0.3 + 0.5 * k) {
        out.push(' ');
        out.push_str(rng.pick(SIGIL_MARKS));
    }
    out
}

fn cursed(line: &str, rng: &mut Rng, k: f32) -> String {
    let swapped = swap(&lower(line), CURSED, rng, 0.35 + 0.65 * k);
    let mut out = String::new();
    for c in swapped.chars() {
        out.push(c);
        out.push(if rng.chance(0.5) { '\u{337}' } else { '\u{335}' });
    }
    out
}

fn doom(line: &str, rng: &mut Rng, k: f32) -> String {
    let swapped = swap(&lower(line), DOOM, rng, 0.4 + 0.6 * k);
    let mut out = String::new();
    for c in swapped.chars().flat_map(char::to_uppercase) {
        out.push(c);
        if c.is_alphabetic() && rng.chance(0.12 * k) {
            out.push('\u{335}');
        }
    }
    out
}

fn mojibake_latin(line: &str) -> String {
    line.bytes()
        .map(|b| match b {
            0x80..=0x9f => CP1252_HIGH[usize::from(b - 0x80)].unwrap_or('\u{fffd}'),
            _ => char::from(b),
        })
        .collect()
}

fn mojibake_cyrillic(line: &str) -> String {
    let high: Vec<char> = CP1251_HIGH.chars().collect();
    line.bytes()
        .map(|b| match b {
            0x00..=0x7f => char::from(b),
            0x80..=0xbf => high[usize::from(b - 0x80)],
            _ => char::from_u32(0x410 + u32::from(b - 0xc0)).unwrap_or('?'),
        })
        .collect()
}

fn mojibake_japanese(line: &str) -> String {
    let bytes = line.as_bytes();
    let mut out = String::new();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        match b {
            0x00..=0x7f => out.push(char::from(b)),
            0xa1..=0xdf => out.push(char::from_u32(0xff61 + u32::from(b - 0xa1)).unwrap_or('･')),
            0x81..=0x9f | 0xe0..=0xfc if i + 1 < bytes.len() => {
                let pair = usize::from(b) * 256 + usize::from(bytes[i + 1]);
                out.push(KANJI[pair % KANJI.len()]);
                i += 1;
            }
            _ => out.push('・'),
        }
        i += 1;
    }
    out
}

fn corrupt(line: &str, rng: &mut Rng, k: f32) -> String {
    let mut out = String::new();
    for c in line.chars() {
        if c != ' ' && rng.chance(0.1 + 0.5 * k) {
            match rng.below(4) {
                0 => out.push_str(rng.pick(NOISE)),
                1 => {
                    out.push(c);
                    out.push('\u{20de}');
                }
                2 => {
                    out.push(c);
                    out.push_str(rng.pick(NOISE));
                }
                _ => {
                    out.push(c);
                    out.push(c);
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn zalgo(line: &str, rng: &mut Rng, k: f32) -> String {
    const UP: &[u32] = &[
        0x300, 0x301, 0x302, 0x303, 0x304, 0x305, 0x306, 0x307, 0x308, 0x309, 0x30a, 0x30b, 0x30c, 0x30d,
        0x30e, 0x30f, 0x310, 0x311, 0x312, 0x313, 0x314, 0x33d, 0x33e, 0x33f, 0x340, 0x341, 0x342, 0x343,
        0x344, 0x346, 0x34a, 0x34b, 0x34c, 0x350, 0x351, 0x352, 0x357, 0x35b, 0x363, 0x364, 0x365, 0x366,
        0x367, 0x368, 0x369, 0x36a, 0x36b, 0x36c, 0x36d, 0x36e, 0x36f,
    ];
    const DOWN: &[u32] = &[
        0x316, 0x317, 0x318, 0x319, 0x31c, 0x31d, 0x31e, 0x31f, 0x320, 0x321, 0x322, 0x323, 0x324, 0x325,
        0x326, 0x327, 0x328, 0x329, 0x32a, 0x32b, 0x32c, 0x32d, 0x32e, 0x32f, 0x330, 0x331, 0x332, 0x333,
        0x339, 0x33a, 0x33b, 0x33c, 0x345, 0x347, 0x348, 0x349, 0x34d, 0x34e, 0x353, 0x354, 0x355, 0x356,
        0x359, 0x35a,
    ];
    const MIDDLE: &[u32] = &[0x334, 0x335, 0x336, 0x337, 0x338];
    let most = 1 + (k * 9.0) as usize;
    let mut out = String::new();
    for c in line.chars() {
        out.push(c);
        if c.is_whitespace() {
            continue;
        }
        for _ in 0..rng.below(most + 1) {
            out.extend(char::from_u32(*rng.pick(UP)));
        }
        if rng.chance(0.3 * k) {
            out.extend(char::from_u32(*rng.pick(MIDDLE)));
        }
        for _ in 0..rng.below(most + 1) {
            out.extend(char::from_u32(*rng.pick(DOWN)));
        }
    }
    out
}

/// A symbol for the end of a word, or None, more often with `k`.
fn word_end(rng: &mut Rng, k: f32) -> Option<&'static str> {
    rng.chance(0.35 + 0.65 * k).then(|| *rng.pick(WORD_ENDS))
}

/// A symbol after words (the last one always gets one).
fn word_ends(line: &str, rng: &mut Rng, k: f32) -> String {
    let words: Vec<&str> = line.split(' ').collect();
    let last = words.iter().rposition(|w| !w.is_empty());
    let mut out = String::new();
    for (i, w) in words.iter().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        out.push_str(w);
        if !w.is_empty() {
            let end = if Some(i) == last { Some(*rng.pick(WORD_ENDS)) } else { word_end(rng, k) };
            out.extend(end);
        }
    }
    out
}

/// The line between a pair of symbols.
fn frame(line: &str, rng: &mut Rng) -> String {
    if line.trim().is_empty() {
        return line.to_string();
    }
    let (open, close) = rng.pick(FRAMES);
    format!("{open}{line}{close}")
}

/// Every word through one of the glyph presets, picked at random.
fn chaos(line: &str, rng: &mut Rng, k: f32) -> String {
    const MIX: &[&str] =
        &["sigil", "cursed", "syllabic", "cjk", "ethiopic", "runic", "corrupt", "zalgo", "fraktur", "greek"];
    line.split(' ')
        .map(|w| {
            let id = *rng.pick(MIX);
            let word = if preset(id).is_some_and(|p| p.latin) { translit(w) } else { w.to_string() };
            styled_line(id, &word, rng, k * 0.6)
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Words become numbers, joined by operators, ending in a made-up total.
fn equation(line: &str, rng: &mut Rng) -> String {
    let words: Vec<&str> = line.split_whitespace().collect();
    if words.is_empty() {
        return String::new();
    }
    const OPS: &[&str] = &[" + ", " - ", " * ", " / "];
    let mut out = String::new();
    for (i, w) in words.iter().enumerate() {
        if i > 0 {
            out.push_str(rng.pick(OPS));
        }
        let digits = 1 + w.chars().count().min(6);
        let n = w.chars().fold(7u64, |n, c| n.wrapping_mul(31).wrapping_add(u64::from(c)))
            % 10u64.pow(digits as u32);
        out.push_str(&n.to_string());
    }
    let total = 1_000 + rng.next() % 9_999_000;
    let total = total.to_string();
    let mut grouped = String::new();
    for (i, c) in total.chars().enumerate() {
        if i > 0 && (total.len() - i).is_multiple_of(3) {
            grouped.push(' ');
        }
        grouped.push(c);
    }
    format!("{out} = {grouped}")
}

fn chant(line: &str, rng: &mut Rng, k: f32) -> String {
    if line.trim().is_empty() {
        return line.to_string();
    }
    let mut out = String::new();
    for c in upper(line).chars() {
        if c == ' ' {
            out.push(if rng.chance(0.3) { ' ' } else { '.' });
            continue;
        }
        out.push(c);
        let consonant = c.is_alphabetic() && !"AEIOUY".contains(c);
        if consonant && rng.chance(0.15 + 0.45 * k) {
            out.push(c);
        }
        if rng.chance(0.06 * k) {
            out.push('?');
        }
    }
    out.push_str(" >>");
    out
}

fn syllabic(line: &str, rng: &mut Rng, k: f32) -> String {
    let mut out = String::new();
    for c in map(line, SYLLABIC).chars() {
        out.push(c);
        if c != ' ' && rng.chance(0.15 * k) {
            out.push_str(rng.pick(SYLLABIC_DOTS));
        }
    }
    out
}

fn ogham(line: &str) -> String {
    if line.trim().is_empty() {
        return line.to_string();
    }
    let body = lower(line).replace("ng", "ᚍ").replace(' ', "\u{1680}");
    format!("᚛{}᚜", map(&body, OGHAM))
}

fn runic(line: &str) -> String {
    let body = lower(line).replace("th", "ᚦ").replace("ng", "ᛜ").replace(' ', "᛫");
    map(&body, RUNIC)
}

fn witch(line: &str, rng: &mut Rng, k: f32) -> String {
    if line.trim().is_empty() {
        return line.to_string();
    }
    let words: Vec<String> =
        lower(line).split(' ').map(|w| upper(&swap(w, WITCH, rng, 0.5 + 0.5 * k))).collect();
    let mut out = String::new();
    if rng.chance(0.5 + 0.5 * k) {
        out.push_str(rng.pick(WITCH_MARKS));
        out.push(' ');
    }
    for (i, w) in words.iter().enumerate() {
        if i > 0 {
            if rng.chance(0.5 * k) {
                out.push(' ');
                out.push_str(rng.pick(WITCH_MARKS));
            }
            out.push(' ');
        }
        out.push_str(w);
    }
    if rng.chance(0.5 * k) {
        out.push(' ');
        out.push_str(rng.pick(WITCH_MARKS));
    }
    out
}

fn cyber(line: &str, rng: &mut Rng, k: f32) -> String {
    if line.trim().is_empty() {
        return line.to_string();
    }
    let body = upper(&map(&lower(line), CYBER));
    let mut out = String::from("[ ");
    for c in body.chars() {
        if c == ' ' {
            out.push_str(if rng.chance(0.5) { " // " } else { "_" });
            continue;
        }
        out.push(c);
        if rng.chance(0.12 * k) {
            out.push_str(rng.pick(&["▓", "░", "▒", "█"]));
        }
    }
    out.push_str(" ]");
    out
}

fn vaporwave(line: &str, rng: &mut Rng, k: f32) -> String {
    if line.trim().is_empty() {
        return line.to_string();
    }
    const TAILS: &[&str] = &["「ｴｽﾃﾃｨｯｸ」", "【夢】", "「ｳｪｲﾌﾞ」", "【光】", "「ﾘﾗｯｸｽ」"];
    let wide: String = alphabet(&upper(line), 0xff21, Some(0xff41), Some(0xff10), &[]);
    let spaced: Vec<String> =
        wide.split(' ').map(|w| w.chars().map(String::from).collect::<Vec<_>>().join(" ")).collect();
    let mut out = spaced.join("\u{3000}\u{3000}");
    if rng.chance(0.3 + 0.7 * k) {
        out.push(' ');
        out.push_str(rng.pick(TAILS));
    }
    out
}

fn upside_down(line: &str) -> String {
    map(&lower(line), UPSIDE_DOWN).chars().rev().collect()
}

fn mirror(line: &str) -> String {
    map(&lower(line), MIRROR).chars().rev().collect()
}

fn leet(line: &str, rng: &mut Rng, k: f32) -> String {
    let mut out = String::new();
    for c in lower(line).chars() {
        match lookup(LEET, c) {
            Some(g) if rng.chance(0.3 + 0.7 * k) => {
                // The plain digit first; the drawn ones only at high intensity.
                let i = if k > 0.6 && rng.chance(k - 0.4) { rng.below(g.len()) } else { 0 };
                out.push_str(g[i]);
            }
            _ => out.push(c),
        }
    }
    out
}

/// Letters inside each word shuffled; the first and last stay.
fn scramble(line: &str, rng: &mut Rng, k: f32) -> String {
    line.split(' ')
        .map(|w| {
            let mut chars: Vec<char> = w.chars().collect();
            let letters = chars.iter().filter(|c| c.is_alphabetic()).count();
            if letters >= 4 && chars.iter().all(|c| c.is_alphabetic()) && rng.chance(0.3 + 0.7 * k) {
                let n = chars.len();
                for i in (2..n - 1).rev() {
                    let j = 1 + rng.below(i);
                    chars.swap(i, j);
                }
            }
            chars.into_iter().collect::<String>()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn sponge(line: &str, rng: &mut Rng, k: f32) -> String {
    let mut up = false;
    line.chars()
        .flat_map(|c| {
            if !c.is_alphabetic() {
                return vec![c];
            }
            up = if rng.chance(k * 0.5) { up } else { !up };
            if up {
                c.to_uppercase().collect()
            } else {
                c.to_lowercase().collect()
            }
        })
        .collect()
}

fn braille(line: &str) -> String {
    let mut out = String::new();
    for c in lower(line).chars() {
        if c.is_ascii_digit() {
            out.push('⠼');
            let letter = if c == '0' { 'j' } else { char::from(b'a' + (c as u8 - b'1')) };
            out.push_str(lookup(BRAILLE, letter).map_or("", |g| g[0]));
        } else {
            match lookup(BRAILLE, c) {
                Some(g) => out.push_str(g[0]),
                None => out.push(c),
            }
        }
    }
    out
}

fn morse(line: &str) -> String {
    line.split_whitespace()
        .map(|w| {
            lower(w)
                .chars()
                .filter_map(|c| lookup(MORSE, c).map(|g| g[0].replace('.', "·").replace('-', "−")))
                .collect::<Vec<_>>()
                .join(" ")
        })
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" / ")
}

fn binary(line: &str) -> String {
    line.bytes().map(|b| format!("{b:08b}")).collect::<Vec<_>>().join(" ")
}

fn preset(id: &str) -> Option<&'static Preset> {
    PRESETS.iter().find(|p| p.id == id)
}

/// One line through one preset (the text already transliterated if needed).
fn styled_line(id: &str, line: &str, rng: &mut Rng, k: f32) -> String {
    match id {
        "sigil" => sigil(line, rng, k),
        "tilde" => marks(line, '\u{360}', false, "   "),
        "cursed" => cursed(line, rng, k),
        "doom" => doom(line, rng, k),
        "mojibake-latin" => mojibake_latin(line),
        "mojibake-cyrillic" => mojibake_cyrillic(line),
        "mojibake-japanese" => mojibake_japanese(line),
        "corrupt" => corrupt(line, rng, k),
        "zalgo" => zalgo(line, rng, k),
        "chaos" => chaos(line, rng, k),
        "equation" => equation(line, rng),
        "chant" => chant(line, rng, k),
        "syllabic" => syllabic(line, rng, k),
        "cjk" => map(line, CJK),
        "ethiopic" => map(line, ETHIOPIC),
        "greek" => map(line, GREEK),
        "ogham" => ogham(line),
        "runic" => runic(line),
        "fraktur" => alphabet(line, 0x1d56c, Some(0x1d586), None, &[]),
        "script" => alphabet(line, 0x1d4d0, Some(0x1d4ea), None, &[]),
        "double-struck" => alphabet(
            line,
            0x1d538,
            Some(0x1d552),
            Some(0x1d7d8),
            &[('C', 'ℂ'), ('H', 'ℍ'), ('N', 'ℕ'), ('P', 'ℙ'), ('Q', 'ℚ'), ('R', 'ℝ'), ('Z', 'ℤ')],
        ),
        "monospace" => alphabet(line, 0x1d670, Some(0x1d68a), Some(0x1d7f6), &[]),
        "bold" => alphabet(line, 0x1d5d4, Some(0x1d5ee), Some(0x1d7ec), &[]),
        "circled" => alphabet(line, 0x24b6, Some(0x24d0), Some(0x245f), &[('0', '⓪')]),
        "squared" => alphabet(&upper(line), 0x1f130, None, None, &[]),
        "negative" => alphabet(&upper(line), 0x1f150, None, None, &[]),
        "fullwidth" => alphabet(line, 0xff21, Some(0xff41), Some(0xff10), &[(' ', '\u{3000}')]),
        "small-caps" => map(line, SMALL_CAPS),
        "witch-house" => witch(line, rng, k),
        "cyber" => cyber(line, rng, k),
        "vaporwave" => vaporwave(line, rng, k),
        "upside-down" => upside_down(line),
        "mirror" => mirror(line),
        "leet" => leet(line, rng, k),
        "scramble" => scramble(line, rng, k),
        "sponge" => sponge(line, rng, k),
        "overline" => marks(line, '\u{305}', true, " "),
        "underline" => marks(line, '\u{332}', true, " "),
        "strike" => marks(line, '\u{336}', true, " "),
        "slashed" => marks(line, '\u{338}', false, " "),
        "symbol-letters" => swap(line, SYMBOL_LETTERS, rng, 0.3 + 0.7 * k),
        "word-ends" => word_ends(line, rng, k),
        "frames" => frame(line, rng),
        "braille" => braille(line),
        "morse" => morse(line),
        "binary" => binary(line),
        _ => line.to_string(),
    }
}

/// `text` in the style `id`.
pub fn style(id: &str, text: &str, p: &TextParams) -> MoryResult<String> {
    let preset = preset(id).ok_or_else(|| MoryError::InvalidParams(format!("unknown text style {id}")))?;
    if text.chars().count() > MAX_CHARS {
        return Err(MoryError::InvalidParams(format!("text styles take up to {MAX_CHARS} characters")));
    }
    let latin = match p.latin {
        Latin::Auto => preset.latin,
        Latin::Always => true,
        Latin::Never => false,
    };
    let text = text.replace("\r\n", "\n");
    let text = if latin { translit(&text) } else { text };
    let k = f32::from(p.intensity.min(100)) / 100.0;
    let mut rng = Rng::new(p.seed, id);
    let mut lines: Vec<String> = text.split('\n').map(|line| styled_line(id, line, &mut rng, k)).collect();
    if id == "upside-down" {
        lines.reverse();
    }
    Ok(lines.join("\n"))
}

/// Styled text as a picture.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TextImageParams {
    /// Pixels, 8–400.
    pub font_size: u32,
    pub color: [u8; 3],
    /// None: transparent.
    pub background: Option<[u8; 3]>,
    /// Around the text, as a share of the font size.
    pub padding: f32,
    /// The picture's size in pixels. None: as the text needs. One side
    /// given: the other follows the text's proportions. Both: exactly that,
    /// the text redrawn to fit and centred (never stretched).
    pub width: Option<u32>,
    pub height: Option<u32>,
}

impl Default for TextImageParams {
    fn default() -> Self {
        Self {
            font_size: 64,
            color: [255, 255, 255],
            background: None,
            padding: 0.5,
            width: None,
            height: None,
        }
    }
}

/// Fonts Windows ships for the scripts the styles use; anything else falls
/// back to whichever system font has the character.
pub(crate) const FONTS: &str =
    "'Segoe UI', 'Segoe UI Symbol', 'Segoe UI Historic', 'Cambria Math', Ebrima, Gadugi, \
                     'Yu Gothic UI', 'Microsoft YaHei UI', 'Segoe UI Emoji', sans-serif";

/// The largest picture side, pixels.
const MAX_SIDE: f32 = 16_384.0;

pub(crate) fn system_fonts() -> Arc<usvg::fontdb::Database> {
    static FONTS_DB: OnceLock<Arc<usvg::fontdb::Database>> = OnceLock::new();
    FONTS_DB
        .get_or_init(|| {
            let mut db = usvg::fontdb::Database::new();
            db.load_system_fonts();
            Arc::new(db)
        })
        .clone()
}

pub(crate) fn hex(c: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

pub(crate) fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

const TOO_BIG: &str = "the picture would be larger than 16384 px; make the font smaller";

/// The drawn text at `size` px, cut to its ink (and to whole lines'
/// height), transparent around.
fn ink(lines: &[&str], size: f32, color: [u8; 3]) -> MoryResult<image::RgbaImage> {
    let line_height = size * 1.5;
    // Laid out on a canvas far larger than needed, then cut to the ink.
    let mut svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\">\
         <g font-family=\"{FONTS}\" font-size=\"{size}\" fill=\"{fill}\" xml:space=\"preserve\">",
        w = MAX_SIDE * 4.0,
        h = (lines.len() as f32 + 2.0) * line_height,
        fill = hex(color),
    );
    for (i, line) in lines.iter().enumerate() {
        if !line.trim().is_empty() {
            svg.push_str(&format!(
                "<text x=\"{size}\" y=\"{}\">{}</text>",
                (i as f32 + 1.0) * line_height,
                xml_escape(line)
            ));
        }
    }
    svg.push_str("</g></svg>");
    let options = usvg::Options { fontdb: system_fonts(), ..Default::default() };
    let tree = usvg::Tree::from_str(&svg, &options).map_err(|e| MoryError::Image(format!("text: {e}")))?;
    let layout = tree.root().abs_bounding_box();
    if layout.width() <= 0.0 || layout.height() <= 0.0 {
        return Err(MoryError::Image("the text draws nothing with the installed fonts".into()));
    }
    // The layout box leaves out stacked marks (Zalgo): draw with room to
    // spare around it, then cut to the pixels actually drawn.
    let margin = size * 4.0;
    let (cw, ch) = (layout.width() + 2.0 * margin, layout.height() + 2.0 * margin);
    if cw > MAX_SIDE * 1.5 || ch > MAX_SIDE * 1.5 {
        return Err(MoryError::InvalidParams(TOO_BIG.into()));
    }
    let mut canvas = tiny_skia::Pixmap::new(cw.ceil() as u32, ch.ceil() as u32)
        .ok_or_else(|| MoryError::Image("text: empty picture".into()))?;
    let shift = tiny_skia::Transform::from_translate(margin - layout.left(), margin - layout.top());
    resvg::render(&tree, shift, &mut canvas.as_mut());
    let drawn = image::RgbaImage::from_raw(canvas.width(), canvas.height(), canvas.take_demultiplied())
        .ok_or_else(|| MoryError::Image("text: bad picture size".into()))?;
    // Ink rows and columns, joined with every line's own box so a line of
    // dots or dashes keeps a line's height.
    let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
    for (x, y, px) in drawn.enumerate_pixels() {
        if px[3] > 0 {
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
        }
    }
    if x0 > x1 {
        return Err(MoryError::Image("the text draws nothing with the installed fonts".into()));
    }
    let first_line_top = margin - layout.top() + line_height - size * 1.1;
    let last_line_bottom = margin - layout.top() + lines.len() as f32 * line_height + size * 0.35;
    let y0 = y0.min(first_line_top.max(0.0) as u32);
    let y1 = y1.max((last_line_bottom as u32).min(drawn.height() - 1));
    Ok(image::imageops::crop_imm(&drawn, x0, y0, x1 - x0 + 1, y1 - y0 + 1).to_image())
}

/// `text` (already styled) drawn into a PNG at `output`: cut to the text plus
/// the padding, or at the size asked for; returns the picture's size.
pub fn render(text: &str, p: &TextImageParams, output: &Path) -> MoryResult<(u32, u32)> {
    if text.trim().is_empty() {
        return Err(MoryError::InvalidParams("there is no text to draw".into()));
    }
    if text.chars().count() > MAX_CHARS * 8 {
        return Err(MoryError::InvalidParams("the text is too long to draw".into()));
    }
    let lines: Vec<&str> = text.split('\n').collect();
    let size = p.font_size.clamp(8, 400) as f32;
    let padding = p.padding.clamp(0.0, 4.0);
    let mut cut = ink(&lines, size, p.color)?;
    let pad = (size * padding).round() as u32;
    let natural = (cut.width() + 2 * pad, cut.height() + 2 * pad);
    let (w, h) = match (p.width.filter(|v| *v > 0), p.height.filter(|v| *v > 0)) {
        (None, None) => natural,
        (Some(w), None) => (w, (u64::from(w) * u64::from(natural.1) / u64::from(natural.0)).max(1) as u32),
        (None, Some(h)) => ((u64::from(h) * u64::from(natural.0) / u64::from(natural.1)).max(1) as u32, h),
        (Some(w), Some(h)) => (w, h),
    };
    if w as f32 > MAX_SIDE || h as f32 > MAX_SIDE {
        return Err(MoryError::InvalidParams(TOO_BIG.into()));
    }
    if (w, h) != natural {
        // Redrawn at the font size that fits, not scaled as pixels.
        let k = (w as f32 / natural.0 as f32).min(h as f32 / natural.1 as f32);
        cut = ink(&lines, (size * k).max(1.0), p.color)?;
        if cut.width() > w || cut.height() > h {
            // Rounding can leave a pixel or two over: fit those exactly.
            let f = (w as f32 / cut.width() as f32).min(h as f32 / cut.height() as f32);
            let (fw, fh) =
                ((cut.width() as f32 * f).max(1.0) as u32, (cut.height() as f32 * f).max(1.0) as u32);
            cut = image::imageops::resize(&cut, fw, fh, image::imageops::FilterType::Lanczos3);
        }
    }
    let fill = match p.background {
        Some(bg) => image::Rgba([bg[0], bg[1], bg[2], 255]),
        None => image::Rgba([0, 0, 0, 0]),
    };
    let mut out = image::RgbaImage::from_pixel(w, h, fill);
    // Centred; with the natural size that is exactly the padding.
    let x = i64::from(w.saturating_sub(cut.width()) / 2);
    let y = i64::from(h.saturating_sub(cut.height()) / 2);
    image::imageops::overlay(&mut out, &cut, x, y);
    out.save_with_format(output, image::ImageFormat::Png).map_err(imageio::img_err)?;
    Ok((w, h))
}

/// `text` in every style, in `PRESETS` order.
pub fn style_all(text: &str, p: &TextParams) -> MoryResult<Vec<Styled>> {
    PRESETS.iter().map(|preset| Ok(Styled { id: preset.id, text: style(preset.id, text, p)? })).collect()
}

// ---- mixing ----------------------------------------------------------------------------

/// How several styles share one text.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MixMode {
    /// Inside every word the letters change style in short runs, so a word
    /// reads as one piece made of several styles.
    #[default]
    #[serde(alias = "letters")]
    Blend,
    /// Every word in one of the styles.
    Words,
    /// One style over the other, in order (Fraktur, then Zalgo, then Strikethrough…).
    Layers,
}

/// Styles that add symbols around words instead of changing letters: in a
/// mix they go over the result (a symbol after words, a frame around lines).
const DECOR: &[&str] = &["word-ends", "frames"];

/// Styles that move letters around: they never blend inside a word, only take whole words.
const WHOLE_WORDS: &[&str] = &["upside-down", "mirror", "scramble", "equation", "chaos"];

/// A combining mark: it belongs to the letter before it.
fn is_mark(c: char) -> bool {
    matches!(u32::from(c), 0x300..=0x36f | 0x1ab0..=0x1aff | 0x1dc0..=0x1dff | 0x20d0..=0x20ff | 0xfe20..=0xfe2f)
}

/// Letters with their marks.
fn clusters(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for c in text.chars() {
        match out.last_mut() {
            Some(last) if is_mark(c) => last.push(c),
            _ => out.push(c.to_string()),
        }
    }
    out
}

/// `word` in the style `id`, one entry per letter, or None when the style
/// does not keep letters in place (mojibake, Morse, runes for "th"…). Marks
/// a style sets apart with spaces (Sigil's seals) are left out.
fn per_letter(id: &str, word: &str, rng: &mut Rng, k: f32) -> Option<Vec<String>> {
    if WHOLE_WORDS.contains(&id) {
        return None;
    }
    let n = word.chars().count();
    let styled = styled_line(id, word, rng, k);
    let fits = |s: &str| Some(clusters(s)).filter(|c| c.len() == n);
    fits(&styled).or_else(|| styled.split(' ').find_map(fits))
}

/// `text` with several styles mixed. One style is the same as `style`.
/// Symbol styles that add rather than change (word ends, frames) go over the
/// mixed words.
pub fn mix(text: &str, styles: &[String], mode: MixMode, p: &TextParams) -> MoryResult<String> {
    let presets = styles
        .iter()
        .map(|id| preset(id).ok_or_else(|| MoryError::InvalidParams(format!("unknown text style {id}"))))
        .collect::<MoryResult<Vec<_>>>()?;
    match presets.as_slice() {
        [] => return Err(MoryError::InvalidParams("choose styles to mix".into())),
        [one] => return style(one.id, text, p),
        _ => {}
    }
    if text.chars().count() > MAX_CHARS {
        return Err(MoryError::InvalidParams(format!("text styles take up to {MAX_CHARS} characters")));
    }
    if mode == MixMode::Layers {
        return presets.iter().try_fold(text.to_string(), |acc, preset| style(preset.id, &acc, p));
    }
    let ends = presets.iter().any(|p| p.id == "word-ends");
    let frames = presets.iter().any(|p| p.id == "frames");
    let presets: Vec<&Preset> = presets.into_iter().filter(|p| !DECOR.contains(&p.id)).collect();
    // One alphabet for the whole mix: Cyrillic next to Latin inside a word looks broken.
    let latin = match p.latin {
        Latin::Auto => presets.iter().any(|p| p.latin),
        Latin::Always => true,
        Latin::Never => false,
    };
    let text = text.replace("\r\n", "\n");
    let text = if latin { translit(&text) } else { text };
    let k = f32::from(p.intensity.min(100)) / 100.0;
    let mut rng = Rng::new(p.seed, "mix");
    let mut words = Mixer { presets: &presets, mode, k, last: usize::MAX };
    let mut lines = Vec::new();
    for line in text.split('\n') {
        let mut out = String::new();
        for (w, word) in line.split(' ').enumerate() {
            if w > 0 {
                out.push(' ');
            }
            if word.is_empty() {
                continue;
            }
            words.word(&mut out, word, &mut rng);
            if ends {
                out.extend(word_end(&mut rng, k));
            }
        }
        lines.push(if frames { frame(&out, &mut rng) } else { out });
    }
    Ok(lines.join("\n"))
}

/// Words in the mixed letter styles.
struct Mixer<'a> {
    presets: &'a [&'static Preset],
    mode: MixMode,
    k: f32,
    /// The style used last: neighbours must differ to read as a mix.
    last: usize,
}

impl Mixer<'_> {
    fn next(&mut self, from: &[usize], rng: &mut Rng) -> usize {
        let choices: Vec<usize> = from.iter().copied().filter(|&i| i != self.last).collect();
        let i = if choices.is_empty() { from[0] } else { *rng.pick(&choices) };
        self.last = i;
        i
    }

    /// `word` appended to `out`; as is when only symbol styles are mixed.
    fn word(&mut self, out: &mut String, word: &str, rng: &mut Rng) {
        let n_styles = self.presets.len();
        if n_styles == 0 {
            out.push_str(word);
            return;
        }
        let forms: Vec<Option<Vec<String>>> = if self.mode == MixMode::Blend {
            self.presets.iter().map(|preset| per_letter(preset.id, word, rng, self.k)).collect()
        } else {
            Vec::new()
        };
        let blendable: Vec<usize> = (0..forms.len()).filter(|&i| forms[i].is_some()).collect();
        if blendable.len() < 2 {
            let all: Vec<usize> = (0..n_styles).collect();
            let i = self.next(&all, rng);
            out.push_str(&styled_line(self.presets[i].id, word, rng, self.k));
            return;
        }
        // Runs of one to three letters, each in another style.
        let n = word.chars().count();
        let mut at = 0;
        while at < n {
            let run = (1 + rng.below(3)).min(n - at);
            let i = self.next(&blendable, rng);
            let letters = forms[i].as_ref().expect("blendable");
            out.extend(letters[at..at + run].iter().map(String::as_str));
            at += run;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(id: &str, text: &str) -> String {
        style(id, text, &TextParams::default()).unwrap()
    }

    #[test]
    fn every_preset_runs_and_is_stable() {
        let text = "Астрал в гидре\nboги 42, hello!";
        for preset in PRESETS {
            let a = s(preset.id, text);
            assert!(!a.is_empty(), "{}", preset.id);
            assert_eq!(a, s(preset.id, text), "{} is not deterministic", preset.id);
        }
        assert_eq!(style_all(text, &TextParams::default()).unwrap().len(), PRESETS.len());
    }

    #[test]
    fn the_seed_rerolls_only_random_presets() {
        let other = TextParams { seed: 99, ..Default::default() };
        let text = "ногти тараканы пьют";
        for preset in PRESETS {
            let changed = style(preset.id, text, &other).unwrap() != s(preset.id, text);
            if !preset.random {
                assert!(!changed, "{} changed with the seed", preset.id);
            }
        }
        assert_ne!(style("zalgo", text, &other).unwrap(), s("zalgo", text));
    }

    #[test]
    fn the_examples() {
        assert_eq!(s("tilde", "в гидре"), "в\u{360}   г\u{360}и\u{360}д\u{360}р\u{360}е\u{360}");
        assert_eq!(translit("Астрал в гидре, щука"), "Astral v gidre, schuka");
        let doom = s("doom", "боги с далеких садов");
        assert_eq!(doom, doom.to_uppercase());
        // Every character of the cursed style carries a slash.
        let cursed = s("cursed", "ногти");
        assert_eq!(cursed.chars().filter(|c| matches!(c, '\u{335}' | '\u{337}')).count(), 5);
        assert!(s("sigil", "астрал").chars().all(|c| !('а'..='я').contains(&c)));
    }

    #[test]
    fn real_encodings() {
        assert_eq!(s("mojibake-latin", "ая"), "Ð°Ñ\u{fffd}");
        assert_eq!(s("mojibake-cyrillic", "Привет"), "РџСЂРёРІРµС‚");
        assert_eq!(s("binary", "A"), "01000001");
        assert_eq!(s("morse", "sos"), "··· −−− ···");
        assert_eq!(s("morse", "да нет"), "−·· ·− / −· · −");
        assert_eq!(s("braille", "мир 1"), "⠍⠊⠗ ⠼⠁");
        assert_eq!(s("ogham", "song"), "᚛ᚄᚑᚍ᚜");
        assert_eq!(s("runic", "the"), "ᚦᛖ");
    }

    #[test]
    fn letter_forms() {
        assert_eq!(s("fraktur", "Ab"), "𝕬𝖇");
        assert_eq!(s("double-struck", "CR1"), "ℂℝ𝟙");
        assert_eq!(s("circled", "a1"), "ⓐ①");
        assert_eq!(s("fullwidth", "Hi 1"), "Ｈｉ\u{3000}１");
        assert_eq!(s("upside-down", "hello\nab"), "qɐ\nollǝɥ");
        assert_eq!(s("small-caps", "Мир"), "ᴍɪʀ");
    }

    #[test]
    fn renders_transparent_and_on_a_colour() {
        let dir = tempfile::tempdir().unwrap();
        let text = s("doom", "боги\nсадов");
        let clear = dir.path().join("clear.png");
        let p = TextImageParams { font_size: 40, ..Default::default() };
        let (w, h) = render(&text, &p, &clear).unwrap();
        assert!(w > 80 && h > 80, "{w}x{h}");
        let img = image::open(&clear).unwrap().to_rgba8();
        assert_eq!(img.get_pixel(0, 0)[3], 0);
        // Some white ink somewhere.
        assert!(img.pixels().any(|px| px[3] == 255 && px[0] > 200));
        let solid = dir.path().join("solid.png");
        render(&text, &TextImageParams { background: Some([10, 20, 30]), ..p.clone() }, &solid).unwrap();
        assert_eq!(image::open(&solid).unwrap().to_rgba8().get_pixel(0, 0), &image::Rgba([10, 20, 30, 255]));
        // Other scripts draw too (fallback fonts).
        render(&s("runic", "astral"), &p, &dir.path().join("runes.png")).unwrap();
        assert!(render("   ", &p, &dir.path().join("empty.png")).is_err());
        // An exact size: the picture is that size, the text centred inside.
        let exact = dir.path().join("exact.png");
        let sized = TextImageParams { width: Some(800), height: Some(300), ..p.clone() };
        assert_eq!(render(&text, &sized, &exact).unwrap(), (800, 300));
        let img = image::open(&exact).unwrap().to_rgba8();
        assert!(img.pixels().any(|px| px[3] == 255));
        // One side: the other follows the text's proportions.
        let (nw, nh) = render(&text, &p, &clear).unwrap();
        let (ww, wh) = render(&text, &TextImageParams { width: Some(nw * 2), ..p.clone() }, &exact).unwrap();
        assert_eq!(ww, nw * 2);
        assert!((wh as i64 - (nh * 2) as i64).abs() <= 1, "{wh} vs {}", nh * 2);
    }

    #[test]
    fn mixes() {
        let p = TextParams::default();
        let ids = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let text = "one two three four five six";
        // By words: every word in one of the styles, neighbours different, spaces kept.
        let words = mix(text, &ids(&["fraktur", "circled"]), MixMode::Words, &p).unwrap();
        let parts: Vec<&str> = words.split(' ').collect();
        assert_eq!(parts.len(), 6);
        for (w, src) in parts.iter().zip(text.split(' ')) {
            assert!(*w == s("fraktur", src) || *w == s("circled", src), "{w}");
        }
        let kinds: Vec<bool> =
            parts.iter().zip(text.split(' ')).map(|(w, src)| *w == s("fraktur", src)).collect();
        assert!(kinds.windows(2).all(|k| k[0] != k[1]));
        assert_eq!(words, mix(text, &ids(&["fraktur", "circled"]), MixMode::Words, &p).unwrap());
        // Blend: inside a word the letters come from both styles, in place.
        let word = "abcdefghijkl";
        let blend = mix(word, &ids(&["fraktur", "bold"]), MixMode::Blend, &p).unwrap();
        let (fr, bo) = (clusters(&s("fraktur", word)), clusters(&s("bold", word)));
        let got = clusters(&blend);
        assert_eq!(got.len(), word.len());
        assert!(got.iter().enumerate().all(|(i, c)| *c == fr[i] || *c == bo[i]), "{blend}");
        assert!(
            got.iter().enumerate().any(|(i, c)| *c == fr[i])
                && got.iter().enumerate().any(|(i, c)| *c == bo[i])
        );
        // Letters keep their marks; Sigil's seals stay out of a blended word; one alphabet.
        let dark = mix("астрал гидре", &ids(&["sigil", "cursed", "zalgo"]), MixMode::Blend, &p).unwrap();
        assert_eq!(dark.split(' ').count(), 2, "{dark}");
        assert!(dark.chars().all(|c| !('а'..='я').contains(&c)), "{dark}");
        let ru = mix(
            "астрал",
            &ids(&["cursed", "doom"]),
            MixMode::Blend,
            &TextParams { latin: Latin::Never, ..p.clone() },
        )
        .unwrap();
        assert_eq!(clusters(&ru).len(), 6, "{ru}");
        // Layers: one over the other.
        assert_eq!(
            mix("ab", &ids(&["fraktur", "strike"]), MixMode::Layers, &p).unwrap(),
            s("strike", &s("fraktur", "ab"))
        );
        // One style is that style; none or an unknown one is an error.
        assert_eq!(mix(text, &ids(&["bold"]), MixMode::Words, &p).unwrap(), s("bold", text));
        assert!(mix(text, &[], MixMode::Words, &p).is_err());
        assert!(mix(text, &ids(&["bold", "nope"]), MixMode::Words, &p).is_err());
    }

    #[test]
    fn symbols() {
        let full = TextParams { intensity: 100, ..Default::default() };
        // Look-alike symbols, one per letter, Cyrillic as is: С becomes a crescent or the like.
        let sym = style("symbol-letters", "Сон cot", &full).unwrap();
        assert_eq!(sym.chars().count(), 7, "{sym}");
        assert!(sym.chars().all(|c| !c.is_alphabetic() || c == ' '), "{sym}");
        // A symbol after the last word, a pair around the line.
        let ends = s("word-ends", "сон под луной");
        assert!(ends.starts_with("сон") && !ends.ends_with("луной"), "{ends}");
        let framed = s("frames", "сон");
        assert!(framed.contains("сон") && framed != "сон", "{framed}");
        assert_eq!(s("frames", ""), "");
        // In a mix the symbols go after the mixed words and around the line.
        let p = TextParams { intensity: 100, ..Default::default() };
        let ids = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let mixed =
            mix("dark moon", &ids(&["fraktur", "symbol-letters", "word-ends"]), MixMode::Blend, &p).unwrap();
        assert!(!mixed.contains("dark") && !mixed.ends_with('n'), "{mixed}");
        let only = mix("сон", &ids(&["word-ends", "frames"]), MixMode::Blend, &p).unwrap();
        assert!(only.contains("сон") && only.len() > "сон".len() + 4, "{only}");
    }

    #[test]
    fn latin_override_and_limits() {
        let never = TextParams { latin: Latin::Never, ..Default::default() };
        assert_eq!(style("fraktur", "мир", &never).unwrap(), "мир");
        assert!(style("nope", "x", &TextParams::default()).is_err());
        assert!(style("tilde", &"x".repeat(MAX_CHARS + 1), &TextParams::default()).is_err());
    }
}
