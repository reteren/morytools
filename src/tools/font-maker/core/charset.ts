/**
 * The characters Font Maker offers, by group, in the order of the glyph grid
 * (docs/tools/font-maker.md): Latin, Cyrillic, digits, punctuation, accented
 * Latin, more Cyrillic, symbols.
 */

export interface CharGroup {
  id: string
  chars: string[]
}

const range = (from: string, to: string): string[] => {
  const out: string[] = []
  for (let c = from.codePointAt(0)!; c <= to.codePointAt(0)!; c++) out.push(String.fromCodePoint(c))
  return out
}

const withYo = (letters: string[], yo: string, after: string): string[] => {
  const i = letters.indexOf(after)
  return [...letters.slice(0, i + 1), yo, ...letters.slice(i + 1)]
}

export const CHAR_GROUPS: CharGroup[] = [
  { id: 'latin-upper', chars: range('A', 'Z') },
  { id: 'latin-lower', chars: range('a', 'z') },
  { id: 'cyrillic-upper', chars: withYo(range('А', 'Я'), 'Ё', 'Е') },
  { id: 'cyrillic-lower', chars: withYo(range('а', 'я'), 'ё', 'е') },
  { id: 'digits', chars: range('0', '9') },
  { id: 'punctuation', chars: [...'.,:;!?\'"-()[]{}/\@#$%&*+=<>^_`|~'] },
  {
    id: 'latin-accents',
    chars: [
      ...'ÀÁÂÃÄÅÆÇÈÉÊËÌÍÎÏÐÑÒÓÔÕÖØÙÚÛÜÝÞŸŒŠŽŁŚĆŹŻĄĘŃČŘĞİŞ',
      ...'àáâãäåæçèéêëìíîïðñòóôõöøùúûüýþÿßœšžłśćźżąęńčřğış',
    ],
  },
  { id: 'cyrillic-extra', chars: [...'ҐґЄєІіЇїЎў'] },
  { id: 'symbols', chars: [...'«»„“”‘’–—…•·№§©®™°±×÷€₽£¥¢¿¡←↑→↓'] },
]

export const ALL_CHARS: string[] = CHAR_GROUPS.flatMap((g) => g.chars)
