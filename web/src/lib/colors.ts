/** Colors for playlists. Blocks always carry a name too, so color never stands alone. */
export const COLORS = [
  '#3b82f6',
  '#f97316',
  '#14b8a6',
  '#a855f7',
  '#ec4899',
  '#22c55e',
  '#eab308',
  '#ef4444',
  '#6366f1',
  '#0ea5e9',
  '#84cc16',
  '#b45309',
  '#be185d',
  '#15803d',
  '#7c8ba1',
  '#c4a484',
]

/** Lightness, and two axes for the color. Distances are about as large as they look. */
type Lab = [number, number, number]

function lab(hex: string): Lab {
  const [r, g, b] = [1, 3, 5].map((i) => {
    const v = parseInt(hex.slice(i, i + 2), 16) / 255
    return v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4
  }) as Lab
  const l = Math.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b)
  const m = Math.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b)
  const s = Math.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b)
  return [
    0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s,
    1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s,
    0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s,
  ]
}

function hex([light, a, b]: Lab): string {
  const l = (light + 0.3963377774 * a + 0.2158037573 * b) ** 3
  const m = (light - 0.1055613458 * a - 0.0638541728 * b) ** 3
  const s = (light - 0.0894841775 * a - 1.291485548 * b) ** 3
  const parts = [
    4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
    -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
    -0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s,
  ].map((v) => {
    const x = v <= 0.0031308 ? v * 12.92 : 1.055 * v ** (1 / 2.4) - 0.055
    const byte = Math.round(Math.min(1, Math.max(0, x)) * 255)
    return byte.toString(16).padStart(2, '0')
  })
  return `#${parts.join('')}`
}

/** Names have to be readable on any color, with light and with dark pages. */
function calm(color: string): string {
  const [l, a, b] = lab(color)
  const wanted = Math.min(0.82, Math.max(0.48, l))
  return Math.abs(wanted - l) < 0.005 ? color : hex([wanted, a, b])
}

/** For more playlists than there are prepared colors. */
const MORE = [0.7, 0.55, 0.8].flatMap((light) =>
  Array.from({ length: 24 }, (_, i) => {
    const angle = (i * 15 * Math.PI) / 180
    return hex([light, 0.13 * Math.cos(angle), 0.13 * Math.sin(angle)])
  }),
)
/** Two colors that are closer are hard to tell apart. */
const NEAR = 0.09

type Colored = { id: number; settings: { color?: string } }

/**
 * A color for each item of some lists, by its place there. Those chosen by hand stay as they are,
 * and all others get one that nothing else has. Whoever was there first keeps it.
 */
export function colorsOf(...lists: Colored[][]): Map<number, string>[] {
  const used = lists
    .flat()
    .filter((x) => x.settings.color)
    .map((x) => lab(calm(x.settings.color!)))
  const distance = (color: string) => {
    const [l, a, b] = lab(color)
    return Math.min(Infinity, ...used.map((u) => Math.hypot(u[0] - l, u[1] - a, u[2] - b)))
  }
  return lists.map((list) => {
    const colors = new Map<number, string>()
    for (const { id, settings } of [...list].sort((a, b) => a.id - b.id)) {
      if (settings.color) {
        colors.set(id, calm(settings.color))
        continue
      }
      const start = id % 8
      const wanted = [...COLORS.slice(start, 8), ...COLORS.slice(0, start), ...COLORS.slice(8)]
      const all = [...wanted, ...MORE]
      const color =
        all.find((c) => distance(c) > NEAR) ??
        all.reduce((best, c) => (distance(c) > distance(best) ? c : best))
      used.push(lab(color))
      colors.set(id, color)
    }
    return colors
  })
}
