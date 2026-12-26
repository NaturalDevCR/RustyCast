/** Colors for music: from the artwork, or made up from the name if there is none. */

export function hue(seed: string): number {
  let h = 2166136261
  for (const c of seed) h = Math.imul(h ^ c.codePointAt(0)!, 16777619)
  return (h >>> 0) % 360
}

const cache = new Map<string, Promise<string>>()

/** The dominant color of a picture, as something that CSS understands. */
function dominant(src: string): Promise<string> {
  let found = cache.get(src)
  if (!found) {
    found = measure(src)
    cache.set(src, found)
    if (cache.size > 100) cache.delete(cache.keys().next().value!)
  }
  return found
}

async function measure(src: string): Promise<string> {
  const image = new Image()
  image.src = src
  await image.decode()
  const size = 16
  const canvas = document.createElement('canvas')
  canvas.width = canvas.height = size
  const context = canvas.getContext('2d', { willReadFrequently: true })!
  context.drawImage(image, 0, 0, size, size)
  const { data } = context.getImageData(0, 0, size, size)
  // Colorful pixels count more, so that a small accent wins over a gray background.
  const sum = [0, 0, 0]
  let total = 0
  for (let i = 0; i < data.length; i += 4) {
    const pixel = [data[i]!, data[i + 1]!, data[i + 2]!]
    const weight = (Math.max(...pixel) - Math.min(...pixel)) ** 2 + 1
    total += weight
    for (let k = 0; k < 3; k++) sum[k]! += pixel[k]! * weight
  }
  return `rgb(${sum.map((x) => Math.round(x / total)).join(' ')})`
}

export function invented(seed: string): string {
  return `oklch(0.62 0.17 ${hue(seed)})`
}

export async function tint(src: string | null | undefined, seed: string): Promise<string> {
  if (!src) return invented(seed)
  return dominant(src).catch(() => invented(seed))
}
