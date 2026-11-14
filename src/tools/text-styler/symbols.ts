/**
 * The symbol board under the styles: decorative Unicode symbols to put into
 * the text with a click. First come sets picked by theme (stars, crosses,
 * occult signs…), the kind collected on "cool symbols" sites; then whole
 * Unicode blocks, so every such symbol is there. Characters not yet assigned
 * in a block are left out.
 *
 * Symbols that Windows draws as colour emoji by default get U+FE0E (text
 * presentation), so the board stays one ink, like the rest of the styles.
 */

export interface SymbolSet {
  /** i18n key: text.symbols.set.<id> */
  id: string
  symbols: string[]
}

const VS15 = '︎'
const EMOJI = /\p{Emoji_Presentation}/u
const ASSIGNED = /\p{Assigned}/u
/** Spaces, line breaks and format characters: nothing to see on a key. */
const INVISIBLE = /[\p{Z}\p{C}]/u
const segmenter = new Intl.Segmenter(undefined, { granularity: 'grapheme' })

/** One symbol, drawn as text even where Windows would draw an emoji. */
function asText(s: string): string {
  return [...s].length === 1 && EMOJI.test(s) ? s + VS15 : s
}

/** A picked set: graphemes in order, spaces dropped, no repeats. */
function picked(list: string): string[] {
  const out: string[] = []
  for (const { segment } of segmenter.segment(list)) {
    if (!segment.trim()) continue
    const s = asText(segment)
    if (!out.includes(s)) out.push(s)
  }
  return out
}

/** Every assigned character of the ranges, inclusive. */
function blocks(...ranges: [number, number][]): string[] {
  const out: string[] = []
  for (const [from, to] of ranges) {
    for (let c = from; c <= to; c++) {
      const s = String.fromCodePoint(c)
      if (ASSIGNED.test(s) && !INVISIBLE.test(s)) out.push(asText(s))
    }
  }
  return out
}

const PICKED: SymbolSet[] = [
  {
    id: 'favorites',
    symbols: picked('♏ ☯ ® ¥ ✝ ⊗ ∫ ✩ ° ｡ ⋆ ✿ ✞ ･ ﾟ ✧ ♱ ⛧ ☽ ☾ ⸸ † ☠ ♡ ★ ☆ ✦ ⛤ ⊹ ˚ ⁺ ₊ ⟡ ☥ ☨ ✟ ⚝ ☓ ✗ ∞ ⚡ ☄ ✵ ❂ ⊙ ◎ ꧁ ꧂ ༺ ༻'),
  },
  {
    id: 'stars',
    symbols: picked(
      '★ ☆ ✦ ✧ ✩ ✪ ✫ ✬ ✭ ✮ ✯ ✰ ⋆ ✶ ✷ ✸ ✹ ✺ ✻ ✼ ✽ ✾ ❂ ❉ ❊ ❋ ✱ ✲ ✳ ✴ ✵ ⁂ ⁎ ⁑ ∗ ⍟ ⚝ ⛤ ⛥ ⛦ ⛧ ⭑ ⭒ ⯨ ⯩ ⯪ ⯫ 🟉 🟊 🟋 🟌 🟍 🟎 🟏 🟐 🟑 🟒 🟓 🟔 ⊹ ⟡ ꙳ ˚ ° ｡ ･ ﾟ ⁺ ₊ ⸝ ⸜ ✺ ✡ ✡︎ 𖤐 𖣔 ✤ ✣ ✢ ❃ ❈ ❇ ❆ ❅ ❄ ✻ ⚹ ⚶ ☄ ⭐ 🌟',
    ),
  },
  {
    id: 'crosses',
    symbols: picked(
      '✝ ✞ ✟ ✠ ☦ ☨ ☩ ☥ ⸸ ♰ ♱ † ‡ ⁜ ✙ ✚ ✛ ✜ ✢ ✣ ✤ ✥ ⛨ ⛪ ☓ ✗ ✘ ✕ ✖ ❌ ❎ ⨯ ╳ ⊕ ⊗ ⊞ ⊠ ⨁ ⨂ ⛌ ⛒ ✇ ⌖ ⌘ ⯐ 🕆 🕇 🕈 🕂 🞡 🞢 🞣 🞤 🞥 🞦 🞧 🞨 🞩 🞪 🞫 🞬 🞭 🞮',
    ),
  },
  {
    id: 'occult',
    symbols: picked(
      '⛧ ⛤ ⛥ ⛦ ☽ ☾ ⸸ ☠ ☥ ♱ ♰ 𖤐 𖣔 ⚸ ⚹ ⚶ ⚴ ⚳ ⚵ ☊ ☋ ☌ ☍ ☿ ♁ ⚚ ⚕ ☤ 🜁 🜂 🜃 🜄 🜍 🜏 🜔 🜕 🜖 🜛 🜞 🜨 🜲 🝆 🝊 🝓 🝞 ⍜ ⎊ ⏃ ⏄ ⏅ ⌬ ⏣ ⟁ ⧖ ⧗ ⧫ ⚰ ⚱ ⚔ ⛓ ☬ ☫ ᛟ ᛉ ᛦ ᚼ ᛝ ⸎ ⸙ ⚉ ⚇ ⚆ ☉ ⚆ 👁 ⛬ ⛮ ⛯ ⟐ ⟠ ⧭ ⧬ ⦻ ⦼',
    ),
  },
  {
    id: 'zodiac',
    symbols: picked(
      '♈ ♉ ♊ ♋ ♌ ♍ ♎ ♏ ♐ ♑ ♒ ♓ ⛎ ☉ ☽ ☾ ☿ ♀ ♁ ♂ ♃ ♄ ♅ ♆ ♇ ⯓ ⯔ ⯕ ⯖ ⚳ ⚴ ⚵ ⚶ ⚷ ⯗ ⯘ ⯙ ⯚ ⯛ ⯜ ⯝ ⯞ ⯟ ☊ ☋ ☌ ☍ ⚺ ⚻ ⚼',
    ),
  },
  {
    id: 'circles',
    symbols: picked(
      '○ ● ◌ ◍ ◎ ◉ ⊙ ⊚ ⊛ ⊕ ⊖ ⊗ ⊘ ⊜ ⦿ ⦾ ⦽ ❍ ❂ ◯ ⭕ ⨀ ⨁ ⨂ ☉ ⚬ ⚭ ⚮ ⚯ ∘ ° ◐ ◑ ◒ ◓ ◔ ◕ ◖ ◗ ◴ ◵ ◶ ◷ ⚆ ⚇ ⚈ ⚉ ⚪ ⚫ ⬤ ⭘ ⨷ ⦶ ⦷ ⦸ ⦹ ⦵ ⧂ ⧃ ⧇ ⧈ ⵔ ⵙ ꙩ ꙫ ꙭ ꙮ ʘ ⓞ ⓪ ⓿',
    ),
  },
  {
    id: 'hearts',
    symbols: picked(
      '♡ ♥ ❤ ❥ ❣ ❦ ❧ ☙ ❢ ღ ɞ ʚ ε ჱ 💕 ✿ ❀ ❁ ✾ ✽ ❃ ❋ ⚘ ⚜ ❦ ꕥ ꕤ ⁕ ✤ ✥ ❊ ✻ ༄ ༉ 𓆸 𓂃 𓇢 𓍯 ⚘ ☘ ♧ ♣ ♤ ♠ ♢ ♦ ꒰ ꒱ ୨ ୧ ⊹ ˚ ₊ ‧ ✧ ⋆ ˖ ᰔ ᥫ᭡ ໒ ꒱',
    ),
  },
  {
    id: 'signs',
    symbols: picked(
      '☯ ☮ ☪ ☸ ☬ ☫ ✡ ☦ ☥ ⚛ ☧ ☤ ⚕ ⚚ ☭ ☢ ☣ ⚠ ♾ ∞ ☯ ⚖ ⚗ ⚙ ⚒ ⚓ ⚔ ⚜ ⚝ ☩ ☨ ☠ ☤ ☫ 🕉 🕎 🛐 ⛩ ⛬ ☬ ⚢ ⚣ ⚤ ⚥ ⚦ ⚧ ⚨ ⚩ ♀ ♂ ⚲ ⚪ ♲ ♳ ♴ ♵ ♶ ♷ ♸ ♹ ♺ ♻ ♼ ♽ ⏻ ⏼ ⏽ ⭘ ⌁ ⌇ ⍾ ⎈ ⎔',
    ),
  },
  {
    id: 'frames',
    symbols: picked(
      '꧁ ꧂ ༺ ༻ ࿇ ࿈ ࿉ ࿊ ࿋ ࿌ 【 】 〖 〗 『 』 「 」 《 》 〈 〉 ⟨ ⟩ ⦅ ⦆ ❨ ❩ ❪ ❫ ❬ ❭ ❮ ❯ ❰ ❱ ❲ ❳ ❴ ❵ ⟦ ⟧ ⟪ ⟫ ⦃ ⦄ ⦇ ⦈ ⦉ ⦊ ⦋ ⦌ ⦗ ⦘ ⧼ ⧽ ꒰ ꒱ ୨ ୧ ︵ ︶ ︷ ︸ ︹ ︺ ︻ ︼ ︽ ︾ ⌒ ‿ ⁀ ⏜ ⏝ ⏞ ⏟ ⎛ ⎞ ⎝ ⎠ ┊ ┆ ╎ ╏ ║ ═ 彡 ミ ⊰ ⊱ ⋘ ⋙ « » ‹ › ⸨ ⸩',
    ),
  },
  {
    id: 'kaomoji',
    symbols: picked(
      '｡ ･ ﾟ ゜ ゛ ˚ ˖ ⁺ ₊ ‧ ⋆ ∗ ⊹ ꒦ ꒷ ꒱ ︶ ︵ ‿ ⁀ ◡ ᴗ ω ꒳ ᴥ ʖ ʘ ◕ ‿ ◠ ⌒ ´ ` ˘ ᵕ ᗜ ᗢ ᓚ ᘏ ᗢ ᐛ ﾉ ヽ ノ ツ シ ッ 乂 ٩ ۶ ง ᕦ ᕤ ┌ ┐ └ ┘ ╯ ╰ ┻ ━ ┳ ︿ ⌓ ⍤ ⍢ ⍨ ⍩ ☉ ⊙ ⩊ ꈍ ꒪ ⌯ ⸝ ⸜ ₍ ₎ ᐡ ᐢ ᐣ ᐟ ᐠ ꜆ ꜀',
    ),
  },
  {
    id: 'arrows',
    symbols: picked(
      '← ↑ → ↓ ↔ ↕ ↖ ↗ ↘ ↙ ⇐ ⇑ ⇒ ⇓ ⇔ ⇕ ⟵ ⟶ ⟷ ⟸ ⟹ ⟺ ↺ ↻ ⟲ ⟳ ⤴ ⤵ ↩ ↪ ⇄ ⇅ ⇆ ⇇ ⇉ ⇊ ⇈ ➜ ➝ ➞ ➟ ➠ ➡ ➢ ➣ ➤ ➥ ➦ ➧ ➨ ➩ ➪ ➫ ➬ ➭ ➮ ➯ ➱ ➲ ➳ ➴ ➵ ➶ ➷ ➸ ➹ ➺ ➻ ➼ ➽ ➾ ⇝ ⇜ ↝ ↜ ⇢ ⇠ ⇣ ⇡ ⬅ ⬆ ⬇ ⬈ ⬉ ⬊ ⬋ ⬌ ⬍ ⭠ ⭡ ⭢ ⭣ ⮐ ⮑ ⮒ ⮓ ➳ ⤞ ⤟ ⤠ ⥈ ⥊ ⥋ ↯ ⭍ ⌁',
    ),
  },
  {
    id: 'shapes',
    symbols: picked(
      '■ □ ▢ ▣ ▤ ▥ ▦ ▧ ▨ ▩ ▪ ▫ ▬ ▭ ▮ ▯ ▰ ▱ ▲ △ ▴ ▵ ▶ ▷ ▸ ▹ ► ▻ ▼ ▽ ▾ ▿ ◀ ◁ ◂ ◃ ◄ ◅ ◆ ◇ ◈ ◊ ⬟ ⬠ ⬡ ⬢ ⬣ ⯃ ⯄ ⯁ ⯂ ⬥ ⬦ ⬧ ⬨ ⬩ ⬪ ⬫ ⬬ ⬭ ⬮ ⬯ ◢ ◣ ◤ ◥ ◸ ◹ ◺ ◿ ⧉ ⧈ ⧠ ⧆ ⟁ △ ⨺ ⨻ ⏢ ⏥ ⌑ ⌗ ⌸ ⌹ ⍁ ⍂ ⎔ ⏏ ⯌ ⯍ ⯎ ⯏',
    ),
  },
  {
    id: 'math',
    symbols: picked(
      '∫ ∬ ∭ ∮ ∯ ∰ ∱ ∲ ∳ ∑ ∏ ∐ √ ∛ ∜ ∞ ∂ ∆ ∇ ∈ ∉ ∋ ∌ ∩ ∪ ⊂ ⊃ ⊄ ⊅ ⊆ ⊇ ≈ ≠ ≡ ≢ ≤ ≥ ≪ ≫ ± ∓ × ÷ ∴ ∵ ∅ ∀ ∃ ∄ ¬ ∧ ∨ ⊻ ⊼ ⊽ ⊥ ⊤ ∠ ∡ ∢ ⌀ ∝ ∼ ≅ ≃ ≋ ⋈ ⋉ ⋊ ⋋ ⋌ ⊢ ⊣ ⊨ ⊩ ⊪ ⊫ ℵ ℶ ℷ ℸ ℘ ℑ ℜ ℧ ℏ ∎ ⨌ ⨍ ⨎ ⨏ ⨐ ⨑ ⨒ ⨓ ⨔ ⨕ ⨖ ⨗ ⨘ ⨙ ⨚ ⨛ ⨜',
    ),
  },
  {
    id: 'marks',
    symbols: picked(
      '® © ™ ℗ ℠ ¥ € £ $ ¢ ₽ ₿ ₩ ₹ ₱ ₴ ₸ ₺ ₼ ₾ ₪ ₫ ₭ ₮ ₲ ₳ ₵ ₶ ₷ ₻ ¤ ฿ § ¶ † ‡ • ‣ ⁃ ※ ⁂ № ℅ ℓ ℮ ℞ ℟ ℣ ℥ ℔ ℈ ℉ ℃ Ω ℧ ℵ ⅍ ⅌ ⅋ ⁋ ⁌ ⁍ ⸎ ⸏ ⸐ ⸑ ⸒ ⸓ ‰ ‱ ′ ″ ‴ ⁗ ¦ ‼ ⁇ ⁈ ⁉ ‽ ⸘ ¿ ¡ ⁓ ⁔ ⁕ ⁖ ⁘ ⁙ ⁚ ⁛ ⁝ ⁞',
    ),
  },
  {
    id: 'misc',
    symbols: picked(
      '♩ ♪ ♫ ♬ ♭ ♮ ♯ 𝄞 𝄢 ☀ ☁ ☂ ☃ ☄ ☼ ❄ ❅ ❆ ⚡ ☈ ☇ ⛆ ⛈ ☔ ☕ ⌛ ⌚ ⏳ ⏰ ✂ ✄ ✈ ✉ ✎ ✏ ✐ ✑ ✒ ✍ ✌ ☚ ☛ ☜ ☝ ☞ ☟ ✓ ✔ ☐ ☑ ☒ ⚐ ⚑ ⛿ ☎ ☏ ⌨ ✆ ⚀ ⚁ ⚂ ⚃ ⚄ ⚅ ♔ ♕ ♖ ♗ ♘ ♙ ♚ ♛ ♜ ♝ ♞ ♟ ♠ ♡ ♢ ♣ ♤ ♥ ♦ ♧ ⚽ ⚾ ⛳ ⛵ ⛺ ⛽ ⚓ ⚒ ⛏ ⛑ ⛟ ⛴ ✪ ⌂ ⌬',
    ),
  },
  {
    id: 'lines',
    symbols: picked(
      '░ ▒ ▓ █ ▀ ▄ ▌ ▐ ▖ ▗ ▘ ▙ ▚ ▛ ▜ ▝ ▞ ▟ ─ ━ │ ┃ ┄ ┅ ┆ ┇ ┈ ┉ ┊ ┋ ╱ ╲ ╳ ═ ║ ╔ ╗ ╚ ╝ ╠ ╣ ╦ ╩ ╬ ┌ ┐ └ ┘ ├ ┤ ┬ ┴ ┼ ╭ ╮ ╯ ╰ ╌ ╍ ╴ ╵ ╶ ╷ ⎯ ⎺ ⎻ ⎼ ⎽ ⏤ ‗ ‾ ﹏ ﹋ ﹌ ﹍ ﹎ ﹉ ﹊ 〰 ⌇ ⸺ ⸻',
    ),
  },
]

/**
 * Whole Unicode blocks, every symbol in them. The ranges stop where Windows 11
 * fonts do (checked in 2.10.5): the newest alchemical signs, arrows and chess
 * pieces of Unicode 15–16 would be empty boxes, the blank Braille cell a blank key.
 */
const BLOCKS: SymbolSet[] = [
  { id: 'block.misc', symbols: blocks([0x2600, 0x26ff]) },
  { id: 'block.dingbats', symbols: blocks([0x2700, 0x27bf]) },
  { id: 'block.ornaments', symbols: blocks([0x1f650, 0x1f67f]) },
  { id: 'block.geometric', symbols: blocks([0x25a0, 0x25ff], [0x1f780, 0x1f7d8]) },
  { id: 'block.symbolsArrows', symbols: blocks([0x2b00, 0x2b95], [0x2b97, 0x2bff]) },
  { id: 'block.arrows', symbols: blocks([0x2190, 0x21ff], [0x27f0, 0x27ff], [0x2900, 0x297f], [0x1f800, 0x1f8b1]) },
  { id: 'block.technical', symbols: blocks([0x2300, 0x23ff]) },
  { id: 'block.math', symbols: blocks([0x2200, 0x22ff], [0x2980, 0x29ff], [0x2a00, 0x2aff]) },
  { id: 'block.letterlike', symbols: blocks([0x2100, 0x214f]) },
  { id: 'block.enclosed', symbols: blocks([0x2460, 0x24ff], [0x2776, 0x2793]) },
  { id: 'block.alchemy', symbols: blocks([0x1f700, 0x1f773]) },
  { id: 'block.box', symbols: blocks([0x2500, 0x259f]) },
  { id: 'block.punctuation', symbols: blocks([0x2010, 0x205e], [0x2e00, 0x2e5d]) },
  { id: 'block.currency', symbols: blocks([0x20a0, 0x20c0]) },
  { id: 'block.braille', symbols: blocks([0x2801, 0x28ff]) },
]

export const SYMBOL_SETS: SymbolSet[] = [...PICKED, ...BLOCKS]
