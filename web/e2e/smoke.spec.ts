import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { expect, test, type Page } from '@playwright/test'
import { data, wav } from './data.ts'

test.describe.configure({ mode: 'serial' })

let page: Page
const problems: string[] = []

test.beforeAll(async ({ browser }) => {
  page = await browser.newPage()
  page.on('pageerror', (e) => problems.push(e.message))
  page.on('console', (m) => m.type() === 'error' && problems.push(m.text()))
})
test.afterEach(() => {
  expect(problems.splice(0)).toEqual([])
})

const button = (name: string | RegExp) => page.getByRole('button', { name })
const go = (name: string) => page.getByRole('link', { name, exact: true }).click()

test('the first visit creates the administrator', async () => {
  await page.goto('/')
  const code = readFileSync(join(data, 'setup-code'), 'utf8').trim()
  await page.getByLabel('Setup code').fill(code)
  await page.getByLabel('User').fill('admin')
  await page.getByLabel('Password').fill('only-for-this-test')
  await button('Create account').click()
  await expect(page.getByText('There are no stations yet')).toBeVisible()
})

test('music is uploaded and analyzed', async () => {
  await go('Music library')
  const files = [220, 262, 330, 392, 440, 523].map((hz) => ({
    name: `Tone ${hz}.wav`,
    mimeType: 'audio/wav',
    buffer: wav(hz, 14),
  }))
  await page.locator('input[type=file][accept]').setInputFiles(files)
  await expect(page.getByText('6 of 6 uploaded')).toBeVisible()
  await expect(page.getByText('0:14').first()).toBeVisible({ timeout: 20_000 })
  await expect(page.getByText('Being analyzed')).toHaveCount(0, { timeout: 20_000 })

  await button(/^Tone 440/).click()
  const dialog = page.getByRole('dialog')
  await dialog.getByLabel('Title').fill('Concert pitch')
  await dialog.getByLabel('Artist').fill('Tuning Fork')
  await dialog.getByRole('button', { name: 'Save', exact: true }).click()
  await expect(page.getByText('Saved')).toBeVisible()
  const mark = dialog.getByRole('slider', { name: 'Start' })
  await mark.press('Shift+ArrowRight')
  await dialog.getByRole('button', { name: 'Save cue points' }).click()
  await dialog.getByRole('button', { name: 'Close' }).click()
  await page.getByLabel('Search by title').fill('tuning')
  await expect(page.getByRole('row')).toHaveCount(2)
  await expect(button(/^Concert pitch/)).toBeVisible()
})

test('a station plays the folder of a playlist', async () => {
  await button('New station').click()
  await page.getByRole('dialog').getByLabel('Name').fill('Lobby')
  await button('Create').click()
  await expect(page).toHaveURL(/playlists$/)
  await button('New playlist').click()
  await page.getByRole('dialog').getByLabel('Name').fill('Day')
  await button('Save').click()
  await expect(page.getByText('This playlist is empty')).toBeVisible()
  await page.getByLabel('Add folder').selectOption({ label: 'Main folder' })
  await expect(page.getByText('Concert pitch')).toBeVisible()
  await go('On air')
  await expect(page.locator('main').getByText('On air', { exact: true })).toHaveCount(2, {
    timeout: 20_000,
  })
  await expect(page.getByRole('heading', { name: 'Up next' })).toBeVisible()

  await button('Listen').click()
  await expect(page.getByText('1 listening')).toBeVisible({ timeout: 15_000 })
  await button('Stop listening').first().click()
  await expect(page.getByText('0 listening')).toBeVisible({ timeout: 15_000 })

  await button('Add track').click()
  await page.getByRole('dialog').getByLabel('Search by title').fill('concert')
  await button('Play next: Concert pitch').click()
  await page.getByRole('dialog').getByRole('button', { name: 'Close' }).click()
  await expect(page.locator('ol > li').first()).toContainText('Concert pitch')
})

test('the sound changes at once and is saved on request', async () => {
  await go('Sound')
  const band = page.getByRole('slider', { name: 'Band 5' })
  await band.focus()
  for (let i = 0; i < 6; i++) await band.press('ArrowUp')
  await expect(band).toHaveAttribute('aria-valuenow', '3')
  await expect(page.getByText('not saved')).toBeVisible()
  await button('Save').first().click()
  await expect(page.getByText('not saved')).toHaveCount(0)
  await page.reload()
  await expect(page.getByRole('slider', { name: 'Band 5' })).toHaveAttribute('aria-valuenow', '3')
  await page.getByLabel('Preset').selectOption({ label: 'Bar' })
  await expect(page.getByRole('slider', { name: 'Band 1', exact: true })).toHaveAttribute(
    'aria-valuenow',
    '3',
  )
  await expect(
    page
      .getByRole('region', { name: 'Levels' })
      .getByText(/-\d+\.\d/)
      .first(),
  ).toBeVisible()
})

test('programs and clockwheels appear in the week', async () => {
  await go('Schedule')
  await button('New program').click()
  const dialog = page.getByRole('dialog')
  await dialog.getByLabel('Name').fill('Breakfast')
  await button('Save').click()
  await go('Schedule')
  const line = (name: string) => page.getByRole('group', { name })
  await expect(line('Breakfast').getByTitle(/08:00–12:00/)).toHaveCount(7)
  // It is empty, so the rotation goes on.
  await expect(line('Breakfast')).toContainText('no tracks')
  await expect(line('What is heard').getByTitle(/^Breakfast/)).toHaveCount(0)
  await button('New clockwheel').click()
  await dialog.getByLabel('Name').fill('Evening')
  await button('Add step').click()
  await button('Add hours').click()
  await button('Save').click()
  await expect(line('Evening').getByRole('button')).toHaveCount(8)

  // Everything keeps its own line, and the first one tells who wins.
  await page.getByRole('button', { name: 'Day', exact: true }).click()
  await expect(line('What is heard').getByText('Evening')).toBeVisible()
  await expect(line('Day').getByTitle(/another program is heard here/)).toBeVisible()
})

test('guests request songs on the public page', async ({ browser }) => {
  await go('Settings')
  // These few short tracks would all count as played recently.
  for (const same of ['Same file', 'Same song', 'Same artist'])
    await page.getByLabel(same).fill('0')
  await page.getByLabel('Accept requests').check()
  await page.getByLabel('Somebody has to approve').check()
  await button('Save').click()
  await expect(page.getByText('Saved')).toBeVisible()

  const guest = await browser.newPage({ viewport: { width: 375, height: 700 } })
  await guest.goto('/p/lobby')
  await guest.getByRole('button', { name: 'Request a song' }).click()
  await guest.getByLabel('Search by title').fill('tone 220')
  await expect(guest.getByRole('button', { name: /^Request: / })).toHaveCount(1)
  await guest.getByRole('button', { name: /^Request: / }).click()
  await expect(guest.getByText('To be approved')).toBeVisible()
  await guest.getByRole('dialog').getByRole('button', { name: 'Close' }).click()
  await guest.getByRole('button', { name: 'Listen' }).click()
  // Without the spinner, it is really playing.
  const stop = guest.getByRole('button', { name: 'Stop listening' })
  await expect(stop.locator('.lucide-square')).toBeVisible({ timeout: 15_000 })

  await go('Requests')
  await button('Approve').click()
  await expect(page.getByText('Waiting', { exact: true }).last()).toBeVisible()
  await go('Listeners')
  await expect(page.getByRole('cell', { name: '127.0.0.1', exact: true })).toBeVisible({
    timeout: 15_000,
  })
  await guest.close()
})

test('the public page can be designed', async ({ browser }) => {
  await go('Public page')
  const preview = page.frameLocator('iframe')
  await expect(preview.getByRole('heading', { name: 'Lobby' })).toBeVisible()
  await expect(preview.getByRole('button', { name: 'Request a song' })).toBeVisible()

  await page.getByRole('combobox', { name: 'Background' }).selectOption('Gradient')
  await page.getByRole('checkbox', { name: /^Requests/ }).uncheck()
  await page.getByLabel('Text of your own').check()
  await page.getByRole('textbox', { name: 'Text of your own' }).fill('Good morning')
  await button('Move up: Text of your own').click()
  await page.getByRole('textbox', { name: /^CSS/ }).fill('.rc-text { color: rgb(1, 2, 3) }')
  await page
    .getByRole('textbox', { name: /^JavaScript/ })
    .fill("document.addEventListener('rustycast', (e) => (document.title = e.detail.name + '!'))")
  // The preview follows, but nobody else sees it yet.
  await expect(preview.getByText('Good morning')).toHaveCSS('color', 'rgb(1, 2, 3)')
  await expect(preview.getByRole('button', { name: 'Request a song' })).toHaveCount(0)

  const guest = await browser.newPage()
  const errors: string[] = []
  guest.on('console', (m) => m.type() === 'error' && errors.push(m.text()))
  await guest.goto('/p/lobby')
  await expect(guest.getByRole('heading', { name: 'Lobby' })).toBeVisible()
  await expect(guest.getByText('Good morning')).toHaveCount(0)
  await button('Save').click()
  await expect(page.getByText('There are unsaved changes')).toHaveCount(0)
  await guest.reload()
  await expect(guest.getByText('Good morning')).toHaveCSS('color', 'rgb(1, 2, 3)')
  await expect(guest).toHaveTitle('Lobby!')
  expect(errors).toEqual([])
  await guest.close()
})

test('all pages open, in both languages', async () => {
  for (const name of ['History', 'Listeners', 'Settings', 'Administration']) {
    await go(name)
    await expect(page.getByRole('heading', { level: 1 })).toHaveText(name)
  }
  for (const name of ['Users', 'Server', 'API keys', 'Webhooks', 'Backups', 'Log', 'System']) {
    await go(name)
    await expect(page.getByRole('link', { name, exact: true })).toHaveAttribute(
      'aria-current',
      'page',
    )
  }
  await page.getByRole('combobox', { name: 'Language' }).selectOption('Español')
  await expect(page.getByRole('heading', { level: 1 })).toHaveText('Administración')
  // The server explains in English what is wrong.
  await go('Servidor')
  await page.getByLabel('proxies de confianza').fill('abc')
  await page.keyboard.press('Tab')
  await button('Guardar').click()
  await expect(page.getByText('«abc» no es una dirección IP ni una red')).toBeVisible()
  // The browser reports the refused request as well.
  expect(problems.splice(0)).toEqual([expect.stringContaining('422')])
  await button('Descartar').click()
  await page.getByRole('combobox', { name: 'Idioma' }).selectOption('English')
  await button('Log out').click()
  await expect(button('Log in')).toBeVisible()
})
