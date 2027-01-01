import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import {
  expect,
  test,
  type Locator,
  type Page,
  type Request,
  type WebSocketRoute,
} from '@playwright/test'
import type { components } from '../src/lib/schema.d.ts'
import { data, wav } from './data.ts'

test.describe.configure({ mode: 'serial' })

let page: Page
const problems: string[] = []

test.beforeAll(async ({ browser }) => {
  page = await browser.newPage()
  page.on('pageerror', (e) => problems.push(e.message))
  page.on(
    'console',
    (m) => m.type() === 'error' && problems.push(`${m.text()} ${m.location().url}`),
  )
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

test('migration previews both admin login methods before replacement', async () => {
  const actions: string[] = []
  const endpoint = '**/api/v1/migration'
  await page.route(endpoint, async (route) => {
    const body = route.request().postDataJSON()
    actions.push(body.action)
    if (body.action === 'probe') {
      expect(body.credential).toBe('test-only')
      expect(body.method).toBe(actions.length === 2 ? 'key' : 'password')
      if (body.method === 'password') expect(body.name).toBe('source-admin')
      await route.fulfill({
        json: { phase: 'preview', address: '10.0.0.2', code: 'temporary', total: 2000000 },
      })
    } else if (['prepare', 'schedule', 'refresh'].includes(body.action)) {
      if (body.action === 'prepare')
        expect(body).toEqual({
          action: 'prepare',
          address: '10.0.0.2',
          code: 'temporary',
          minutes: 30,
        })
      await route.fulfill({
        json: {
          phase: 'prepared',
          bytes: 100000,
          sync_peer: '10.0.0.2',
          sync_source: false,
          minutes: body.minutes ?? 0,
          last_sync: 100,
          database_bytes: 64000,
          database_at: 99,
          next_sync: 200,
        },
      })
    } else if (body.action === 'pull') {
      expect(body).toEqual({
        action: 'pull',
        address: '10.0.0.2',
        code: 'temporary',
        replace: true,
      })
      await route.fulfill({ json: { phase: 'copying', bytes: 100000, total: 2000000 } })
    } else {
      await route.fulfill({ json: { phase: 'idle' } })
    }
  })
  await page.goto('/admin/migration')
  for (const method of ['key', 'password']) {
    await page.getByLabel('Access to the source').selectOption(method)
    await page.getByLabel('HTTPS address').fill('https://radio.example.com')
    if (method === 'password') await page.getByLabel('User', { exact: true }).fill('source-admin')
    await page.locator('input[type=password]').fill('test-only')
    await button('Check connection and space').click()
    await expect(page.getByText(/There is enough space/)).toBeVisible()
    if (method === 'key') {
      await expect(page.getByLabel('Update files and database')).toHaveValue('15')
      await page.getByLabel('Update files and database').selectOption('30')
      await button('Prepare copy').click()
      await expect(page.getByText(/The source is still broadcasting/)).toBeVisible()
      await expect(page.getByText(/Verified database · 64 KB/)).toBeVisible()
      await expect(page.getByLabel('Update files and database')).toHaveValue('30')
      await page.getByLabel('Update files and database').selectOption('0')
      await expect(
        page.getByText('Paused', { exact: true }).filter({ visible: true }),
      ).toBeVisible()
      await button('Sync now').click()
      await expect.poll(() => actions.includes('refresh')).toBeTruthy()
      expect(actions).not.toContain('pull')
    }
  }
  await button('Synchronize and activate').click()
  expect(actions).not.toContain('pull')
  await page.getByRole('dialog').getByRole('button', { name: 'Synchronize and activate' }).click()
  await expect(page.getByText('Copying while broadcasting')).toBeVisible()
  await page.unroute(endpoint)
  await page.goto('/')
})

test('prepared migration needs confirmation but no new code and leaves the source on air', async () => {
  const endpoint = '**/api/v1/migration'
  const actions: string[] = []
  await page.route(endpoint, async (route) => {
    const body = route.request().postDataJSON()
    actions.push(body.action)
    if (body.action === 'status') {
      await route.fulfill({
        json: {
          phase: 'prepared',
          sync_peer: '10.5.0.151',
          sync_source: false,
          minutes: 5,
          database_at: 100,
          database_bytes: 64000,
          bytes: 100000,
        },
      })
    } else {
      expect(body).toEqual({ action: 'activate_prepared', address: '10.5.0.151', replace: true })
      await route.fulfill({ json: { phase: 'copying' } })
    }
  })
  await page.goto('/admin/migration')
  const activate = button('Synchronize and activate')
  await expect(activate).toBeVisible({ timeout: 3000 })
  await activate.click()
  const dialog = page.getByRole('dialog')
  await expect(dialog).toContainText('10.5.0.151')
  await expect(dialog).toContainText('keep broadcasting')
  await dialog.getByRole('button', { name: 'Cancel' }).click()
  expect(actions).toEqual(['status'])
  await activate.click()
  await dialog.getByRole('button', { name: 'Synchronize and activate' }).click()
  await expect(page.getByText('Copying while broadcasting')).toBeVisible()
  expect(actions).toEqual(['status', 'activate_prepared'])
  await page.unroute(endpoint)
  await page.goto('/')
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

  await button(/^Tone 440/).dblclick()
  const dialog = page.getByRole('dialog')
  await expect(dialog.getByText('WAV · lossless')).toBeVisible()
  await expect(dialog.getByText('22.05 kHz · 16 bit')).toBeVisible()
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

// Exercise the module without downloading models or running a CPU-intensive analysis.
test('deep analysis installation, settings, queue scopes and removal', async ({ browser }) => {
  const context = await browser.newContext({ storageState: await page.context().storageState() })
  const view = await context.newPage()
  const errors: string[] = []
  view.on('pageerror', (e) => errors.push(e.message))
  const click = (name: string) => view.getByRole('button', { name, exact: true }).click()
  const confirm = (name: string) => view.getByRole('dialog').getByRole('button', { name }).click()
  const actions: string[] = []
  const scopes: unknown[] = []
  const status: components['schemas']['DeepStatus'] = {
    supported: true,
    installed: false,
    small_installed: false,
    external: false,
    ready: false,
    cpus: 24,
    memory: null,
    disk: 8000000000,
    version: null,
    stage: null,
    progress: 0,
    problem: null,
    logs: [],
    running: null,
    current: null,
    jobs: [],
    slots: 1,
    queued: 0,
    paused: null,
    settings: {
      enabled: true,
      automatic: false,
      threads: 2,
      start_hour: 0,
      end_hour: 0,
      paused: false,
    },
  }
  await view.route('**/api/v1/modules/deep', async (route) => {
    const request = route.request()
    if (request.method() === 'POST') {
      const { action } = request.postDataJSON()
      actions.push(action)
      if (action === 'install') Object.assign(status, { stage: 'downloading', progress: 42 })
      if (action === 'install_small') status.small_installed = true
      if (action === 'test') status.problem = 'Model missing'
      if (action === 'repair') {
        status.problem = null
        status.benchmark = {
          seconds: 15.5,
          separation: 11,
          structure: 4,
          threads: 2,
          device: 'cpu',
        }
      }
      if (action === 'clear') status.queued = 0
      if (action === 'uninstall') Object.assign(status, { installed: false, ready: false })
    } else if (request.method() === 'PATCH') {
      status.settings = request.postDataJSON()
      status.paused = status.settings.paused ? 'manual' : 'schedule'
    }
    await route.fulfill({ json: status })
  })
  await view.route('**/api/v1/modules/deep/queue', async (route) => {
    if (route.request().method() === 'POST') {
      scopes.push(route.request().postDataJSON())
      status.queued++
      return route.fulfill({ json: { added: 1 } })
    }
    await route.fulfill({
      json: {
        ready: status.ready,
        queued: status.queued,
        running: status.running,
        jobs: status.jobs,
        current: status.current,
      },
    })
  })
  await view.route('**/api/v1/modules/deep', (route) => route.abort(), { times: 1 })
  await view.goto('/admin/modules')
  await expect(view.getByRole('alert')).toContainText('The server does not answer')
  await click('Try again')
  await click('Install deep analysis')
  await confirm('Install deep analysis')
  await expect(view.getByRole('progressbar')).toHaveAttribute('value', '42')
  await expect(view.getByRole('button', { name: 'Install deep analysis' })).toBeDisabled()
  Object.assign(status, {
    stage: null,
    installed: true,
    ready: true,
    logs: ['Models installed'],
    version: '1.0',
  })
  await expect(view.getByRole('heading', { name: 'Deep analysis', exact: true })).toBeFocused()
  await view.getByText('Module log').click()
  await expect(view.getByText('Models installed')).toBeVisible()
  await click('Test models')
  await expect(view.getByRole('alert')).toContainText('Model missing')
  await click('Repair')
  await expect(view.getByRole('alert')).toHaveCount(0)
  await click('Update')
  const threads = view.getByLabel('CPU threads')
  await expect(threads.locator('option')).toHaveCount(16)
  await expect(view.getByText('2.00×')).toBeVisible()
  const separator = view.getByRole('combobox', { name: 'Separation model' })
  await expect(separator).toHaveValue('demucs')
  await expect(separator.locator('[value=small]')).toBeDisabled()
  await click('Install Stem Fission Small')
  await confirm('Install Stem Fission Small')
  await separator.selectOption('small')
  await expect(view.getByLabel('Parallel tracks')).toBeDisabled()
  await separator.selectOption('demucs')
  await view.getByLabel('Mix with separated vocals and bass').check()
  await threads.selectOption('4')
  await view.getByLabel('Parallel tracks').selectOption('2')
  await view.getByLabel('Automatically queue new songs').check()
  await view.getByLabel('Queue starts at').selectOption('22')
  await view.getByLabel('Queue stops at').selectOption('6')
  await view.route(
    '**/api/v1/folders',
    (route) => route.fulfill({ json: [{ path: '' }, { path: 'IDs/Station' }] }),
    { times: 1 },
  )
  await view.getByText('Deep analysis exclusions', { exact: true }).click()
  await view.getByLabel('Folders and subfolders').fill('Spots')
  await view.getByLabel('Add a library folder').selectOption('IDs/Station', { timeout: 3000 })
  await expect(view.getByLabel('Folders and subfolders')).toHaveValue('Spots\nIDs/Station')
  await view.getByLabel('File names or paths').fill('*.wav\n*promo*')
  await view.getByLabel('Artists', { exact: true }).fill('Radio*')
  await view.getByLabel('Genres', { exact: true }).fill('Speech')
  await view.getByLabel('Minimum duration (seconds)').fill('100')
  await view.getByLabel('Maximum duration (seconds)').fill('90')
  await expect(view.getByRole('button', { name: 'Save settings' })).toBeDisabled()
  await view.getByLabel('Maximum duration (seconds)').fill('420')
  // An immediate pause neither saves nor discards the other edits.
  await click('Pause queue')
  await expect(view.getByText('Paused manually')).toBeVisible()
  expect(status.settings.threads).toBe(2)
  await expect(threads).toHaveValue('4')
  await click('Save settings')
  await expect
    .poll(() => status.settings)
    .toEqual({
      enabled: true,
      automatic: true,
      paused: true,
      threads: 4,
      parallel: 2,
      separator: 'demucs',
      stems: true,
      start_hour: 22,
      end_hour: 6,
      exclusions: {
        folders: 'Spots\nIDs/Station',
        files: '*.wav\n*promo*',
        artists: 'Radio*',
        genres: 'Speech',
        min_seconds: 100,
        max_seconds: 420,
      },
    })
  await click('Resume queue')
  await expect(view.getByText('Waiting for the scheduled hours')).toBeVisible()

  await view.goto('/library')
  await click('Deep analysis of entire library')
  await confirm('Add to analysis queue')
  await expect(view.getByText('1 waiting')).toBeVisible()
  await view.getByRole('checkbox', { name: 'Tone 262' }).check()
  await view.getByRole('checkbox', { name: 'Tone 330' }).check()
  await click('Deep analysis')
  await confirm('Add to analysis queue')
  await expect(view.getByText('2 waiting')).toBeVisible()
  await view.goto('/library?folder=Weekend')
  await click('Deep analysis of folder')
  await confirm('Add to analysis queue')
  await expect(view.getByText('3 waiting')).toBeVisible()
  expect(scopes).toEqual([
    { all: true },
    { tracks: [expect.any(Number), expect.any(Number)] },
    { folder: 'Weekend' },
  ])

  await view.route('**/api/v1/tracks?*', async (route) => {
    const response = await route.fetch()
    const result = await response.json()
    const states = ['done', 'excluded', 'queued', 'queued']
    for (const [i, track] of result.tracks.entries()) {
      track.deep = states[i] ?? null
      if (i === 3) track.id = 999
    }
    await route.fulfill({ response, json: result })
  })
  status.running = 999
  status.current = { title: 'Night song', artist: 'Demo', path: 'Mix/Night.flac' }
  status.jobs = [
    {
      id: 999,
      track: status.current,
      phase: 'separating',
      percent: 42,
      elapsed: 30,
      remaining: 41,
      threads: 2,
      device: 'cpu',
    },
    {
      id: 1000,
      track: { title: 'Second song', artist: '', path: 'Mix/Two.flac' },
      phase: 'structure',
      percent: 72,
      elapsed: 51,
      remaining: 20,
      threads: 2,
      device: 'cpu',
    },
  ]
  await view.goto('/library')
  await expect(view.getByText('Second song')).toBeVisible()
  await expect(view.getByRole('progressbar', { name: 'Demo – Night song' })).toHaveAttribute(
    'value',
    '42',
  )
  await expect(view.getByText('Demo – Night song')).toBeVisible()
  await expect(view.getByText('Mix/Night.flac')).toBeVisible()
  for (const label of ['Deep ✓', 'Excluded', 'Queued', 'Analyzing now']) {
    await expect(view.getByRole('table').getByText(label, { exact: true })).toBeVisible()
  }
  await click('Analyzing now')
  await expect(view).toHaveURL(/view=deep_running/)
  await click('Deep analysis complete')
  await expect(view).toHaveURL(/view=deep_done/)
  await expect(view.getByRole('heading', { name: 'Deep analysis complete' })).toBeVisible()
  await view.goto('/admin/modules')
  await expect(view.getByText('Demo – Night song')).toBeVisible()
  status.running = null
  status.jobs = []
  status.current = null
  status.paused = 'memory'
  await view.goto('/admin/modules')
  await expect(view.getByText('Paused due to low memory')).toBeVisible()
  await click('Clear queue')
  await confirm('Clear queue')
  await expect(view.getByText('0 waiting')).toBeVisible()
  await click('Uninstall')
  await confirm('Uninstall')
  await expect(view.getByRole('button', { name: 'Install deep analysis' })).toBeEnabled()
  expect(actions).toEqual([
    'install',
    'test',
    'repair',
    'update',
    'install_small',
    'clear',
    'uninstall',
  ])
  Object.assign(status, { external: true, installed: true, ready: true, problem: 'missing FFmpeg' })
  await view.setViewportSize({ width: 375, height: 760 })
  await view.evaluate(() => localStorage.setItem('lang', 'es'))
  await view.reload()
  await expect(view.getByRole('heading', { name: 'Análisis profundo', exact: true })).toBeVisible()
  await expect(view.getByRole('alert')).toContainText('Falta FFmpeg')
  await expect(view.getByRole('button', { name: 'Desinstalar', exact: true })).toHaveCount(0)
  await expect(view.getByLabel('Hilos de CPU')).toHaveValue('4')
  await view.getByLabel('Usar GPU si está disponible').uncheck()
  await expect(view.getByLabel('Canciones simultáneas')).toBeEnabled()
  expect(await view.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(375)
  expect(errors).toEqual([])
  await context.close()
})

test('a detected verse can be auditioned and set as the start', async () => {
  // The 14-second tones are too short for automatic structure analysis.
  const url = '**/api/v1/tracks/*/structure'
  const json: components['schemas']['Structure'] = {
    available: false,
    deep: false,
    cached: false,
    processing: false,
    failed: false,
    profiles: [
      { energy: 2, rhythm: 0.2, bass: 0.3, voice: 0.1, level: 0.45, density: 0.4, movement: -0.5 },
    ],
    bars: [],
    marks: [],
    speech: [],
    evidence: { tempo: 0.8, bar: 0.6, voice: 0.88 },
    energy: [2, 7, 8, 6],
    phrases: [4],
    vocals: [[4, 10]],
    sections: [
      {
        kind: 'verse',
        time: 4,
        confidence: 0.9,
        energy: 7,
        soft_intro: true,
        pulse: true,
        phrase: true,
        vocal_in: 0,
      },
    ],
  }
  await page.route(url, (route) => route.fulfill({ json }))
  await page.getByLabel('Search by title').fill('')
  await button(/^Tone 262/).dblclick()
  const dialog = page.getByRole('dialog')
  await expect(dialog.getByText('Detector confidence')).toBeVisible()
  await dialog.getByText('Energy profile', { exact: true }).click()
  await dialog.getByRole('button', { name: /^Energy trend/ }).click()
  await expect(dialog.getByRole('button', { name: /^Energy trend/ })).toHaveAttribute(
    'aria-pressed',
    'true',
  )
  await dialog.getByRole('button', { name: /^Verse at/ }).click()
  const start = dialog.getByRole('spinbutton', { name: /1. Start/ })
  await expect(start).not.toHaveValue('4')
  await dialog.getByRole('button', { name: /Set as start .*Verse/ }).click()
  await expect(start).toHaveValue('4')
  await dialog.getByRole('button', { name: 'Close' }).click()
  await page.unroute(url)
})

test('a section correction survives reopening and can be removed', async () => {
  const track = button(/^Tone 262/)
  await track.dblclick()
  const dialog = page.getByRole('dialog')
  await dialog.getByText('Correct sections', { exact: true }).click()
  await dialog.getByLabel('Position (seconds)').fill('4.25')
  await dialog.getByLabel('Section type').selectOption('verse')
  await dialog.getByRole('button', { name: 'Save correction' }).click()
  const remove = dialog.getByRole('button', { name: /Remove correction.*4.25/ })
  await expect(remove).toBeVisible()
  await dialog.getByRole('button', { name: 'Close' }).click()
  await track.dblclick()
  await dialog.getByText('Correct sections', { exact: true }).click()
  await remove.click()
  await expect(remove).toHaveCount(0)
  await dialog.getByRole('button', { name: 'Close' }).click()
})

test('a song can be heard from any place', async () => {
  await page.getByLabel('Search by title').fill('')
  await button('Listen here: Tone 220').click()
  const place = page.getByRole('slider', { name: 'Position in the song' })
  const at = async () => Number(await place.inputValue())
  await expect(place).toBeEnabled()
  const end = Number(await place.getAttribute('max'))
  expect(end).toBeCloseTo(14, 0)
  await place.fill('8')
  // It goes on from there.
  await expect.poll(at).toBeGreaterThan(8.5)
  await place.press('ArrowLeft')
  expect(await at()).toBeLessThan(7)
  await expect(button('Stop listening: Tone 220')).toBeVisible()
  // What can be done with the selected songs is not behind the player.
  await page.getByRole('row').filter({ hasText: 'Tone 262' }).click()
  await button('Move to the trash').click({ trial: true })
  await button('Cancel').click()
  await button('Stop listening: Tone 220').click()
  await expect(place).toHaveCount(0)
})

test('songs are found by tempo and key', async () => {
  await go('Music library')
  await page.getByLabel('Search by title').fill('')
  await button(/^Tone 262/).dblclick()
  const dialog = page.getByRole('dialog')
  const save = dialog.getByRole('button', { name: 'Save values' })
  const half = dialog.getByRole('button', { name: 'Half the tempo' })
  const twice = dialog.getByRole('button', { name: 'Twice the tempo' })
  const key = dialog.getByRole('combobox', { name: 'Key' })
  // There is nothing to save until something changes.
  await expect(save).toBeDisabled()
  await dialog.getByLabel('BPM').fill('62')
  await expect(save).toBeEnabled()
  await twice.click()
  await key.selectOption('8A')
  await dialog.getByRole('spinbutton', { name: 'Energy' }).fill('8.4')
  await save.click()
  await expect(dialog.getByText('Corrected by hand')).toHaveCount(3)
  await expect(dialog.getByText('Corrected by hand, begins with 8.4, ends with 8.4')).toBeVisible()
  await expect(save).toBeDisabled()
  for (const [there, back] of [
    [half, twice],
    [twice, half],
  ]) {
    await there.click()
    await expect(save).toBeEnabled()
    await back.click()
    await expect(save).toBeDisabled()
  }
  await key.selectOption('9A')
  await expect(save).toBeEnabled()
  await key.selectOption('8A')
  await expect(save).toBeDisabled()
  await dialog.getByRole('button', { name: 'Close' }).click()

  await button('Filters').click()
  await page.getByLabel('BPM from').fill('120')
  await page.getByLabel('BPM to').fill('126')
  await page.getByLabel('BPM to').press('Tab')
  await expect(page.getByRole('row')).toHaveCount(2)
  // An active filter is not signalled by colour only.
  const toggle = button('Filters')
  await expect(toggle).toHaveAccessibleName('Filters (active)')
  await expect(toggle).toHaveAttribute('title', 'Filters (active)')
  await expect(page.getByRole('row', { name: /Tone 262/ })).toContainText('124')
  await page.getByRole('combobox', { name: 'Key' }).selectOption('9A')
  await expect(page.getByRole('row', { name: /Tone 262/ })).toHaveCount(0)
  await page.getByLabel('Include compatible keys').check()
  await expect(page.getByRole('row', { name: /Tone 262/ })).toBeVisible()
  await page.getByRole('combobox', { name: 'Key' }).selectOption('')
  await expect(page.getByLabel('Include compatible keys')).not.toBeChecked()
  const asked = page.waitForRequest((r) => r.url().includes('/api/v1/tracks?'))
  await page.getByLabel('BPM to').fill('127')
  await page.getByLabel('BPM to').press('Tab')
  expect((await asked).url()).not.toContain('compatible')
  await button(/^Clear$/).click()
  await expect(page.getByRole('row')).toHaveCount(7)
  await expect(button('Filters')).toHaveAccessibleName('Filters')
  await button('Filters').click()

  await button(/^Tone 262/).dblclick()
  // The cue points have a button of the same name.
  await dialog
    .getByRole('form', { name: 'Tempo, key and energy' })
    .getByRole('button', { name: 'Back to automatic' })
    .click()
  await expect(dialog.getByText('Not detected')).toHaveCount(2)
  await dialog.getByRole('button', { name: 'Close' }).click()
})

test('equal messages are counted instead of covering the page', async () => {
  await go('Music library')
  await button(/^Tone 262/).dblclick()
  const dialog = page.getByRole('dialog')
  const energy = dialog.getByRole('spinbutton', { name: 'Energy' })
  const messages = page.locator('[popover]')
  await expect(messages).toHaveCount(0)
  for (const [i, value] of ['3', '4', '5'].entries()) {
    await energy.fill(value)
    await dialog.getByRole('button', { name: 'Save values' }).click()
    await expect(messages.getByText('Saved')).toHaveCount(1)
    if (i) await expect(messages).toContainText(`×${i + 1}`)
  }
  await dialog.getByRole('button', { name: 'Close' }).click()
  await messages.getByRole('button', { name: 'Close' }).click()
  await expect(messages).toHaveCount(0)
  await button(/^Tone 262/).dblclick()
  await dialog
    .getByRole('form', { name: 'Tempo, key and energy' })
    .getByRole('button', { name: 'Back to automatic' })
    .click()
  await expect(dialog.getByText('From 1, very calm, to 10')).toBeVisible()
  await dialog.getByRole('button', { name: 'Close' }).click()
})

test('a tempo limit covers what the list shows as that number', async () => {
  const found = await page.request.get('/api/v1/tracks?search=Tone%20262')
  const [{ id }] = (await found.json()).tracks
  const tempo = (bpm: number | null) =>
    page.request.put(`/api/v1/tracks/${id}/rhythm`, {
      headers: { 'X-RustyCast': '1' },
      data: { bpm, key: null },
    })
  const range = async (from: string, to: string) => {
    await page.getByLabel('BPM from').fill(from)
    await page.getByLabel('BPM to').fill(to)
    await page.getByLabel('BPM to').press('Tab')
  }
  const row = page.getByRole('row', { name: /Tone 262/ })
  await button('Filters').click()

  await tempo(109.98)
  await range('110', '')
  await expect(row).toContainText('110')
  await expect(page.getByRole('row')).toHaveCount(2)
  await expect(page.getByLabel('BPM from')).toHaveValue('110')

  await tempo(126.3)
  await range('', '126')
  await expect(row).toContainText('126')
  await expect(page.getByRole('row')).toHaveCount(2)
  await expect(page.getByLabel('BPM to')).toHaveValue('126')
  // A limit with decimals is exact.
  await range('', '126.2')
  await expect(page.getByText('Nothing found.')).toBeVisible()

  await range('111', '110')
  await expect(page.getByRole('alert')).toHaveText('The lowest tempo must not be above the highest')

  await button(/^Clear$/).click()
  await button('Filters').click()
  await tempo(null)
  await expect(page.getByRole('row')).toHaveCount(7)
  // The browser reports the refused requests as well.
  for (const problem of problems.splice(0)) expect(problem).toMatch(/422/)
})

test('a tempo that nobody touched is not sent as a correction', async () => {
  const found = await page.request.get('/api/v1/tracks?search=Tone%20330')
  const [{ id }] = (await found.json()).tracks
  await button(/^Tone 330/).dblclick()
  const dialog = page.getByRole('dialog')
  const saveKey = async (key: string) => {
    await dialog.getByRole('combobox', { name: 'Key' }).selectOption(key)
    const sent = page.waitForRequest((r) => r.url().endsWith(`/tracks/${id}/rhythm`))
    await dialog.getByRole('button', { name: 'Save values' }).click()
    return (await sent).postDataJSON()
  }
  expect(await saveKey('5A')).toEqual({ bpm: null, key: '5A', energy: null })

  // The song changes meanwhile, and another part of the dialog brings the news.
  await page.request.put(`/api/v1/tracks/${id}/rhythm`, {
    headers: { 'X-RustyCast': '1' },
    data: { bpm: 117.35, key: '5A' },
  })
  await dialog.getByRole('slider', { name: 'Start' }).press('Shift+ArrowRight')
  await dialog.getByRole('button', { name: 'Save cue points' }).click()
  await expect(dialog.getByLabel('BPM')).toHaveValue('117.35')
  expect(await saveKey('6A')).toEqual({ bpm: 117.35, key: '6A', energy: null })

  // The cue points have a button of the same name.
  await dialog
    .getByRole('form', { name: 'Tempo, key and energy' })
    .getByRole('button', { name: 'Back to automatic' })
    .click()
  await expect(dialog.getByText('Not detected')).toHaveCount(2)
  await dialog.getByRole('button', { name: 'Close' }).click()
})

test('a new folder is in sight although songs were filtered', async () => {
  await button('Filters').click()
  await page.getByLabel('BPM from').fill('120')
  await page.getByLabel('BPM from').press('Tab')
  await expect(page.getByText('Nothing found.')).toBeVisible()
  await button('New folder').click()
  await expect(page.getByRole('textbox', { name: 'Name' })).toBeVisible()
  await expect(page.getByLabel('BPM from')).toHaveValue('')
  await page.getByRole('textbox', { name: 'Name' }).press('Escape')
  await page.keyboard.press('Delete')
  await expect(page.getByRole('row')).toHaveCount(7)
  await button('Filters').click()
})

test('the library shows how far the analysis is', async () => {
  const line = button('Details of the analysis')
  const table = page.getByRole('table')
  await expect(line).toHaveCount(0)
  // Moods do not need a station.
  await expect(page.getByRole('button', { name: 'Moods', exact: true })).toBeVisible()
  // Without the list of finished uploads.
  await page.reload()
  await expect(page.getByRole('row', { name: /Tone 262/ })).toBeVisible()
  const place = await table.boundingBox()
  // The songs of this test are ready too soon to look at it.
  const progress = {
    done: 30,
    pending: 10,
    rhythm_pending: 60,
    current: ['Songs/One.mp3'],
    seconds_left: 1500,
    waiting: false,
  }
  await page.route('**/api/v1/library/analysis', (route) => route.fulfill({ json: progress }))
  // The server still tells of its own progress up to a second after its work.
  let real = false
  await page.routeWebSocket(/\/api\/v1\/events/, (ws) => {
    const server = ws.connectToServer()
    server.onMessage((message) => {
      if (real || JSON.parse(String(message)).type !== 'analysis') ws.send(message)
    })
  })
  await page.reload()
  await expect(line).toContainText('Analyzing songs: 30 of 100 · 30 %')
  await expect(page.getByRole('row', { name: /Tone 262/ })).toBeVisible()
  // Nothing moves because of it.
  expect(await table.boundingBox()).toEqual(place)
  await line.click()
  const card = page.getByRole('dialog', { name: 'Analysis of songs' })
  await expect(card).toContainText('30 % · about 25 min left')
  await expect(card).toContainText('New or changed: 10')
  await expect(card).toContainText('Updating musical analysis on playable songs (60)')
  await expect(card).toContainText('Now: One.mp3')
  await expect(card.getByRole('progressbar')).toHaveAttribute('value', '30')
  await card.getByRole('button', { name: 'Close' }).click()
  real = true
  await page.unroute('**/api/v1/library/analysis')
  await page.reload()
  await expect(page.getByText(/^6 tracks · .*MB/)).toBeVisible()
  await expect(line).toHaveCount(0)
  expect(await table.boundingBox()).toEqual(place)
})

test('a list that cannot be loaded says why', async () => {
  const rows = page.getByRole('row')
  const alert = page.getByRole('alert')
  const range = async (from: string, to: string) => {
    await page.getByLabel('BPM from').fill(from)
    await page.getByLabel('BPM to').fill(to)
    await page.getByLabel('BPM to').press('Tab')
  }
  await page.getByLabel('Search by title').fill('')
  await rows.filter({ hasText: 'Tone 220' }).click()
  await expect(page.getByText('1 selected')).toBeVisible()
  await button('Filters').click()
  await range('200', '100')
  await expect(alert).toHaveText('The lowest tempo must not be above the highest')
  await expect(rows).toHaveCount(1)
  await expect(page.getByText('1 selected')).toHaveCount(0)
  // Another place starts without rows.
  await button('All music').first().click()
  await expect(alert).toHaveText('The lowest tempo must not be above the highest')
  await range('', '')
  await expect(rows).toHaveCount(7)
  await expect(alert).toHaveCount(0)
  await button('Filters').click()
  await go('Music library')
  await expect(rows).toHaveCount(7)

  // Without an answer, a refresh keeps the rows. Another order cannot show them.
  await page.route('**/api/v1/tracks?*', (route) => route.abort())
  const found = await page.request.get('/api/v1/tracks?search=Tone%20330')
  const [{ id }] = (await found.json()).tracks
  // Nothing on the page shows that a refresh failed. When the second one is asked for, the first
  // has been dealt with.
  for (let refresh = 0; refresh < 2; refresh++) {
    const lost = page.waitForEvent('requestfailed')
    await page.request.put(`/api/v1/tracks/${id}/rhythm`, {
      headers: { 'X-RustyCast': '1' },
      data: { bpm: null, key: null },
    })
    await lost
  }
  await expect(rows).toHaveCount(7)
  await expect(alert).toHaveCount(0)
  await button('Length').click()
  await expect(alert).toHaveText('The server does not answer')
  await expect(rows).toHaveCount(1)
  await page.unroute('**/api/v1/tracks?*')
  await button(/^Name/).click()
  await expect(rows).toHaveCount(7)
  await expect(alert).toHaveCount(0)

  // The browser reports the requests that were meant to fail.
  for (const problem of problems.splice(0)) expect(problem).toMatch(/422|ERR_FAILED/)
})

test('an uncertain tempo or key is marked', async () => {
  await page.route('**/api/v1/tracks?*', async (route) => {
    const response = await route.fetch()
    const body: { tracks: components['schemas']['Track'][] } = await response.json()
    for (const track of body.tracks) {
      track.tempo = { ...track.tempo, value: 128, doubtful: true }
      track.key = { ...track.key, value: '5A', doubtful: true }
    }
    await route.fulfill({ response, json: body })
  })
  await button('Length').click()
  const row = page.getByRole('row', { name: /Tone 262/ })
  for (const value of ['128', '5A']) {
    const cell = row.getByRole('cell', { name: new RegExp(`^${value}`) })
    await expect(cell.getByText('?', { exact: true })).toBeVisible()
    await expect(cell).toContainText('(uncertain)')
  }
  await page.unroute('**/api/v1/tracks?*')
  await button(/^Name/).click()
  await expect(row).not.toContainText('(uncertain)')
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

  // Songs that join on their own.
  const rules = page.getByRole('form', { name: 'Rules' })
  const songs = page.getByRole('list', { name: 'Songs' }).getByRole('listitem')
  await rules.getByLabel('Add rule').selectOption('Artist')
  await expect(rules.getByText('Fill in all rules')).toBeVisible()
  const artist = rules.getByRole('listitem', { name: 'Artist' })
  await artist.getByRole('combobox', { name: 'Artist' }).fill('tuning')
  await expect(artist.locator('datalist option[value="Tuning Fork"]')).toBeAttached()
  await artist.getByRole('combobox', { name: 'Artist' }).fill('tuning fork')
  await page.keyboard.press('Enter')
  await expect(rules.getByText('Fulfil all rules: 1 tracks')).toBeVisible()
  await expect(rules.getByRole('status')).toContainText('Concert pitch')
  await expect(page.getByText('This playlist is empty')).toBeVisible()
  await artist.getByLabel('Condition').selectOption('is not')
  await expect(rules.getByText('Fulfil all rules: 5 tracks')).toBeVisible()
  await rules.getByLabel('Add rule').selectOption('BPM')
  await rules.getByLabel('From').fill('120')
  await expect(rules.getByText('No song fulfils all rules.')).toBeVisible()
  await button('Remove rule: BPM').click()
  await rules.getByLabel('Add rule').selectOption('Energy')
  await rules.getByLabel('From').fill('7')
  // The tones are too short to have an energy.
  await expect(rules.getByText('No song fulfils all rules.')).toBeVisible()
  await button('Remove rule: Energy').click()
  await rules.getByLabel('Add rule').selectOption('Added to the library')
  await rules.getByRole('button', { name: 'Save' }).click()
  await expect(songs).toHaveCount(5)
  await page.reload()
  await expect(songs).toHaveCount(5)
  await expect(rules.getByRole('listitem', { name: 'Artist' })).toContainText('Tuning Fork')
  await expect(rules.getByRole('spinbutton', { name: 'days' })).toHaveValue('30')
  await page.getByRole('link', { name: 'Playlists' }).last().click()
  await expect(page.getByRole('link', { name: /Day/ })).toContainText('Dynamic')
  await page.getByRole('link', { name: /Day/ }).click()
  await button('Remove rule: Artist').click()
  await button('Remove rule: Added to the library').click()
  await rules.getByRole('button', { name: 'Save' }).click()
  await expect(page.getByText('This playlist is empty')).toBeVisible()

  await page.getByLabel('Add folder').selectOption({ label: 'Main folder' })
  await expect(page.getByText('Concert pitch')).toBeVisible()
  await go('On air')
  await expect(page.locator('main').getByText('On air', { exact: true })).toHaveCount(2, {
    timeout: 20_000,
  })
  await expect(page.getByRole('heading', { name: 'Up next' })).toBeVisible()

  await expect(page.locator('ol > li').first()).toContainText('Playlist rotation')
  await button('Listen').click()
  await expect(page.getByText('1 listening')).toBeVisible({ timeout: 15_000 })
  await button('Stop listening').first().click()
  await expect(page.getByText('0 listening')).toBeVisible({ timeout: 15_000 })

  // Nobody silences a station by accident.
  const question = page.getByRole('dialog')
  await button('Pause').click()
  await question.getByRole('button', { name: 'Cancel' }).click()
  await expect(button('Pause')).toBeVisible()
  await button('Pause').click()
  await question.getByRole('button', { name: 'Pause' }).click()
  await button('Resume').click()
  await expect(button('Pause')).toBeVisible()

  await button('Add track').click()
  await page.getByRole('dialog').getByLabel('Search by title').fill('concert')
  await button('Play next: Concert pitch').click()
  await page.getByRole('dialog').getByRole('button', { name: 'Close' }).click()
  await expect(page.locator('ol > li').first()).toContainText('Concert pitch')
})

test('a preview compares both sounds at the same position and falls back', async ({ browser }) => {
  const context = await browser.newContext({ storageState: await page.context().storageState() })
  const view = await context.newPage()
  view.on('pageerror', (e) => problems.push(e.message))
  // What reaches the speakers, and when the clips were started.
  await view.addInitScript(() => {
    const heard = { starts: [] as number[], level: () => 0 }
    Object.assign(window, { heard })
    const { start } = AudioBufferSourceNode.prototype
    AudioBufferSourceNode.prototype.start = function (at = 0, ...rest) {
      heard.starts.push(at)
      start.call(this, at, ...rest)
    }
    const { connect } = AudioNode.prototype
    const meters = new WeakMap<BaseAudioContext, AnalyserNode>()
    AudioNode.prototype.connect = function (this: AudioNode, to: AudioNode, ...rest: number[]) {
      if (to instanceof AudioDestinationNode) {
        const meter = meters.get(this.context) ?? this.context.createAnalyser()
        meters.set(this.context, meter)
        connect.call(this, meter)
        heard.level = () => {
          const data = new Float32Array(32)
          meter.getFloatTimeDomainData(data)
          return data[31]
        }
      }
      return connect.call(this, to, ...rest)
    } as typeof connect
  })
  const level = () =>
    view.evaluate(() => (window as unknown as { heard: { level(): number } }).heard.level())
  const starts = () =>
    view.evaluate(() => (window as unknown as { heard: { starts: number[] } }).heard.starts)
  let answer: 'wait' | 'clip' | 'busy' = 'wait'
  let proceed = () => {}
  let requests = 0
  let originals = 0
  await view.route('**/stations/*/queue/preview', async (route) => {
    const request = route.request()
    expect(request.method()).toBe('POST')
    expect(request.postDataJSON()).toMatchObject({
      index: expect.any(Number),
      from_track: expect.any(Number),
      track: expect.any(Number),
    })
    requests++
    if (answer === 'busy')
      return route.fulfill({ status: 429, json: { code: 'busy', message: 'preview busy' } })
    if (answer === 'wait') await new Promise<void>((resolve) => (proceed = resolve))
    // Four seconds: 0.5 as on air, 0.1 before processing.
    const frame = Buffer.alloc(16)
    ;[0.5, 0.5, 0.1, 0.1].forEach((x, i) => frame.writeFloatLE(x, 4 * i))
    await route
      .fulfill({
        contentType: 'application/octet-stream',
        headers: { 'x-preview-stems': 'vocals,bass', 'x-preview-state': 'settled' },
        body: Buffer.alloc(4 * 48_000 * 16, frame),
      })
      .catch(() => {})
  })
  view.on('request', (r) => {
    if (r.url().endsWith('/audio')) originals++
  })
  await view.goto(page.url())
  const play = view.getByRole('button', { name: /^Preview transition into/ }).first()
  const bar = view.getByRole('region', { name: /^Preview transition into/ })
  const air = bar.getByRole('button', { name: 'On-air sound' })
  const mix = bar.getByRole('button', { name: 'Mix without DSP' })
  const stop = bar.getByRole('button', { name: 'Stop preview' })

  await play.click()
  await expect(bar.getByRole('status')).toHaveText('Rendering the preview…')
  await expect(air).toHaveAttribute('aria-pressed', 'true')
  proceed()
  await expect(bar.getByRole('status')).toContainText('With station processing')
  await expect(bar.getByRole('status')).toContainText('separated tracks')
  // Nothing is normalized on the way.
  await expect.poll(level).toBeCloseTo(0.5, 3)
  await mix.click()
  await expect(bar.getByRole('status')).toContainText('Before station processing')
  await expect.poll(level).toBeCloseTo(0.1, 3)
  await air.focus()
  await view.keyboard.press('Enter')
  await expect.poll(level).toBeCloseTo(0.5, 3)
  const times = await starts()
  expect(times).toHaveLength(2)
  expect(times[0]).toBe(times[1])
  // Somebody changes the sound, and with it every transition.
  const rows = '**/stations/*/queue'
  await view.route(rows, async (route) => {
    const response = await route.fetch()
    const list = await response.json()
    for (const row of list) if (row.preview) row.preview.sound = 'another'
    await route.fulfill({ response, json: list })
  })
  const renew = bar.getByRole('button', { name: 'Render again' })
  await expect(renew).toHaveCount(0)
  const station = Number(new URL(view.url()).pathname.match(/\d+/)?.[0] ?? 1)
  const headers = { 'X-RustyCast': '1' }
  const path = `/api/v1/stations/${station}/dsp/preset`
  await context.request.post(path, { headers, data: { preset: 'bar' } })
  await expect(bar.getByRole('status')).toHaveText('This transition has changed.')
  answer = 'clip'
  await renew.click()
  await expect(renew).toHaveCount(0)
  await expect(bar.getByRole('status')).toContainText('With station processing')
  await expect.poll(level).toBeCloseTo(0.5, 3)
  expect(requests).toBe(2)
  await context.request.post(path, { headers, data: { preset: 'neutral' } })
  // It ends by itself.
  await expect(bar).toHaveCount(0, { timeout: 10_000 })
  expect(requests).toBe(2)
  expect(originals).toBe(0)

  // Stopping also cancels the request, and every preview begins as on air.
  answer = 'wait'
  const canceled = view.waitForEvent('requestfailed', (r) => r.url().endsWith('/queue/preview'))
  await play.click()
  await mix.click()
  await stop.click()
  await canceled
  proceed()
  await expect(bar).toHaveCount(0)
  answer = 'clip'
  await play.click()
  await expect(air).toHaveAttribute('aria-pressed', 'true')
  await expect.poll(level).toBeCloseTo(0.5, 3)
  await stop.click()

  answer = 'busy'
  await play.click()
  await expect(view.getByText(/Playing the standard preview/)).toBeVisible()
  await expect(bar.getByRole('status')).toContainText('without station processing')
  await expect(air).toHaveCount(0)
  await expect.poll(() => originals).toBeGreaterThanOrEqual(2)
  await stop.click()
  await expect(bar).toHaveCount(0)
  await context.close()
})

test('the server renders a real transition for the headphones', async () => {
  const answer = page.waitForResponse((r) => r.url().endsWith('/queue/preview'))
  await page
    .getByRole('button', { name: /^Preview transition into/ })
    .first()
    .click()
  const response = await answer
  expect(response.status()).toBe(200)
  expect(response.headers()['x-preview-stems']).toBe('none')
  const bar = page.getByRole('region', { name: /^Preview transition into/ })
  await expect(bar.getByRole('status')).toHaveText('With station processing')
  await bar.getByRole('button', { name: 'Mix without DSP' }).click()
  await expect(bar.getByRole('status')).toHaveText('Before station processing')
  await bar.getByRole('button', { name: 'Stop preview' }).click()
  await expect(bar).toHaveCount(0)
})

test('songs of a playlist are heard, taken out and moved', async () => {
  await go('Playlists')
  const lobby = page.url()
  await button('New playlist').click()
  const dialog = page.getByRole('dialog')
  await dialog.getByLabel('Name').fill('Night')
  await button('Save').click()
  await expect(page.getByText('This playlist is empty')).toBeVisible()
  await page.goto(lobby)
  await page.getByRole('link', { name: /^Day/ }).click()
  const songs = page.getByRole('list', { name: 'Songs' }).getByRole('listitem')
  const song = (name: string) => songs.filter({ hasText: name })
  await expect(songs).toHaveCount(6)

  await button('Listen here: Concert pitch').click()
  await expect(page.getByRole('slider', { name: 'Position in the song' })).toBeVisible()
  await button('Stop listening: Concert pitch').click()

  // It is in the folder of the playlist, and stays out nevertheless.
  await button('Remove: Concert pitch').click()
  await expect(songs).toHaveCount(5)
  await page.reload()
  await expect(songs).toHaveCount(5)
  await page.getByText('Removed songs (1)').click()
  await button('Bring back: Concert pitch').click()
  await expect(songs).toHaveCount(6)
  await expect(page.getByText('Removed songs')).toHaveCount(0)

  // Several at once go to another playlist.
  await song('Tone 220').getByRole('checkbox').check()
  await song('Tone 262').getByRole('checkbox').check()
  const bar = page.getByRole('toolbar', { name: 'Selection' })
  await bar.getByRole('button', { name: 'Move to another playlist' }).click()
  await expect(dialog.getByRole('button', { name: /^Day/ })).toHaveCount(0)
  await dialog.getByRole('button', { name: /^Night/ }).click()
  await expect(songs).toHaveCount(4)
  await expect(bar).toHaveCount(0)
  await page.goto(lobby)
  await page.getByRole('link', { name: /^Night/ }).click()
  await expect(songs).toHaveCount(2)

  await song('Tone 220').click({ button: 'right' })
  await page.getByRole('menuitem', { name: 'Move to another folder' }).click()
  await expect(dialog.getByRole('button', { name: 'Main folder' })).toBeVisible()
  await dialog.getByRole('button', { name: 'Close' }).click()
  await button('Actions: Tone 220').click()
  await page.getByRole('menuitem', { name: 'Move to the trash' }).click()
  await dialog.getByRole('button', { name: 'Move to the trash' }).click()
  await expect(songs).toHaveCount(1)

  // Everything as it was.
  await go('Music library')
  await page.getByText('Trash', { exact: true }).first().click()
  await page.getByRole('row', { name: /Tone 220/ }).click()
  await button('Restore').first().click()
  await expect(page.getByRole('row', { name: /Tone 220/ })).toHaveCount(0)
  await page.goto(lobby)
  await page.getByRole('link', { name: /^Night/ }).click()
  await button('Settings').click()
  await dialog.getByRole('button', { name: 'Delete' }).click()
  await button('Delete').last().click()
  await page.getByRole('link', { name: /^Day/ }).click()
  await page.getByText('Removed songs (2)').click()
  await button('Bring back: Tone 220').click()
  await button('Bring back: Tone 262').click()
  await expect(songs).toHaveCount(6)
})

test('the library shows the playlists and the length of songs and folders', async () => {
  await go('Music library')
  await button(/^Playlists: Concert pitch \(1\)/).click()
  const dialog = page.getByRole('dialog', { name: 'Playlists with “Concert pitch”' })
  await expect(dialog.getByRole('link', { name: /Day/ })).toContainText('Through the folder')
  await dialog.getByRole('button', { name: 'Close' }).click()
  await button(/^Playlists: Main folder \(1\)/).click()
  await expect(page.getByRole('dialog').getByRole('link', { name: /Day/ })).toContainText(
    'The whole folder',
  )
  await page.getByRole('dialog').getByRole('link', { name: /Day/ }).click()
  await expect(page.getByRole('heading', { name: 'Day' })).toBeVisible()
})

test('Hi-Fi persists, and Snapcast depth is a separate choice', async () => {
  await go('Sound')
  const preset = page.getByRole('combobox', { name: 'Preset' })
  await preset.selectOption('hifi')
  await expect(page.getByText(/Limiter off/)).toBeVisible()
  await page.reload()
  await expect(preset).toHaveValue('hifi')
  const normalize = page.getByRole('checkbox', { name: /^Normalize tracks/ })
  await expect(normalize).not.toBeChecked()
  await expect(page.getByRole('checkbox', { name: /^Snapcast dither/ })).not.toBeChecked()
  await expect(page.getByRole('checkbox', { name: /^Manual track gain/ })).not.toBeChecked()
  await normalize.check()
  await expect(page.getByText('not saved')).toBeVisible()
  await preset.selectOption('neutral')
  await expect(normalize).toBeChecked()
  await expect(page.getByText(/Limiter off/)).toHaveCount(0)
  await go('Listeners')
  await page.getByRole('checkbox', { name: /^Raw audio for Snapcast/ }).check()
  const line = page.locator('input[aria-label="snapserver.conf"]')
  await expect(line).toHaveValue(/48000:16:2&codec=flac/)
  await page.getByLabel('PCM bit depth').selectOption('s24')
  await expect(line).toHaveValue(/48000:24:2&codec=flac/)
  await page.reload()
})

test('EQ dragging keeps the grab offset and scrolling changes only Q', async () => {
  await go('Sound')
  const band = page.getByRole('slider', { name: 'Band 5' })
  await band.scrollIntoViewIfNeeded()
  const box = (await band.boundingBox())!
  const x = box.x + box.width / 2 + 8
  const y = box.y + box.height / 2 - 6
  await page.mouse.move(x, y)
  await page.mouse.down()
  await page.mouse.move(x + 19, y - 15, { steps: 6 })
  await page.mouse.up()
  await expect(page.getByText('not saved')).toBeVisible()
  const moved = (await band.boundingBox())!
  expect(Math.abs(moved.x - box.x - 19)).toBeLessThan(1)
  expect(Math.abs(moved.y - box.y + 15)).toBeLessThan(1)
  const value = (await band.getAttribute('aria-valuetext'))!.split(', Q')[0]
  await page.mouse.wheel(0, -100)
  await expect(band).toHaveAttribute('aria-valuetext', value + ', Q 1.1')
  await page.keyboard.down('Shift')
  await page.mouse.wheel(0, 100)
  await page.keyboard.up('Shift')
  await expect(band).toHaveAttribute('aria-valuetext', value + ', Q 1.09')
  expect((await band.boundingBox())!.y).toBeCloseTo(moved.y)
  await button('Revert').click()
  await expect(band).toHaveAttribute('aria-valuetext', '630 Hz, 0 dB, Q 1')
  await band.scrollIntoViewIfNeeded()
  await band.hover()
  await page.mouse.down()
  await page.keyboard.down('Shift')
  await page.mouse.move(
    (await band.boundingBox())!.x + box.width / 2,
    (await band.boundingBox())!.y + box.height / 2 - 33,
  )
  await page.mouse.up()
  await page.keyboard.up('Shift')
  await expect(band).toHaveAttribute('aria-valuenow', '1')
  await band.dblclick()
  await expect(band).toHaveAttribute('aria-valuenow', '0')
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
  // A late save response cannot discard the edit made just after pressing Save.
  const dsp = '**/api/v1/stations/*/dsp'
  let release!: () => void
  const held = new Promise<void>((resolve) => (release = resolve))
  let saving = false
  await page.route(dsp, async (route) => {
    const request = route.request()
    if (request.method() !== 'PUT' || !request.postDataJSON().save) return route.continue()
    const response = await route.fetch()
    saving = true
    await held
    await route.fulfill({ response })
  })
  await band.press('ArrowUp')
  await button('Save').first().click()
  await expect.poll(() => saving).toBe(true)
  await band.press('ArrowUp')
  const finished = page.waitForResponse(
    (response) => response.url().endsWith('/dsp') && response.request().postDataJSON()?.save,
  )
  release()
  await finished
  await page.unroute(dsp)
  await expect(band).toHaveAttribute('aria-valuenow', '4')
  await expect(page.getByText('not saved')).toBeVisible()
  await button('Save').first().click()
  await expect(page.getByText('not saved')).toHaveCount(0)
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

test('live spectra follow the station and can be switched off together', async () => {
  const spectra = page.getByRole('img', { name: / · Spectrum$/ })
  await expect(spectra).toHaveCount(4)
  for (const processor of ['Automatic level', 'Limiter', 'Stereo image', 'Multiband compressor']) {
    const view = page.getByRole('img', { name: processor + ' · Spectrum' })
    await view.scrollIntoViewIfNeeded()
    await expect(view.getByText('Waiting for audio')).toHaveCount(0)
    await expect
      .poll(() => view.locator('canvas').evaluate((c: HTMLCanvasElement) => c.width))
      .toBeGreaterThan(150)
  }
  const toggle = page.getByRole('checkbox', { name: 'Spectrum' })
  await toggle.uncheck()
  await expect(spectra).toHaveCount(0)
  await toggle.check()
  await expect(spectra).toHaveCount(4)
  await expect(page.getByText('Waiting for audio')).toHaveCount(0)
  await expect(page.getByText('not saved')).toHaveCount(0)
})

test('bands of the equalizer can be dynamic, and a playlist has its own sound', async () => {
  await expect(page.getByText('Before the equalizer')).toBeVisible()
  await page.getByRole('slider', { name: 'Band 4', exact: true }).focus()
  await page.getByRole('checkbox', { name: /^Dynamic/ }).check()
  const range = page.getByRole('slider', { name: 'Range' }).first()
  await expect(range).toHaveAttribute('aria-valuenow', '-6')
  await range.press('ArrowDown')
  await expect(range).toHaveAttribute('aria-valuenow', '-6.5')
  await button('Save as preset').click()
  const dialog = page.getByRole('dialog')
  await dialog.getByLabel('Name').fill('Evening')
  await dialog.getByRole('button', { name: 'Save' }).click()
  await expect(dialog).toHaveCount(0)
  await page.getByRole('combobox', { name: 'Preset' }).selectOption('neutral')

  await page.getByRole('navigation').getByRole('link', { name: 'Playlists' }).click()
  await page.getByRole('link', { name: /^Day/ }).click()
  await button('Settings').click()
  await dialog.getByRole('combobox', { name: /^Sound/ }).selectOption('Evening')
  await dialog.getByRole('button', { name: 'Save' }).click()
  await expect(dialog).toHaveCount(0)
  await page.getByRole('navigation').getByRole('link', { name: 'Sound' }).click()
  // A song from the queue may still be on air, and has no playlist.
  await expect(page.getByText('“Day” is playing with its own preset: Evening')).toBeVisible({
    timeout: 20_000,
  })
})

test('the auto-DJ mixes by tempo and key', async () => {
  await go('On air')
  await go('Auto-DJ')
  await expect(page.getByRole('heading', { name: 'Auto-DJ and playback' })).toBeVisible()
  const planning = page.getByRole('slider', { name: /^Songs to consider/ })
  const votes = page.getByRole('checkbox', { name: /^Use ratings in rotation/ })
  const bass = page.getByRole('checkbox', { name: /^Swap bass/ })
  await expect(votes).not.toBeChecked()
  await expect(planning).toHaveValue('5')
  const entry = page.getByRole('combobox', { name: /^Start mode/ })
  await expect(entry).toHaveValue('original')
  await entry.selectOption('smart')
  const learn = page.getByRole('checkbox', { name: /^Learn from corrections/ })
  await expect(learn).not.toBeChecked()
  await learn.check()
  const limit = page.getByRole('slider', { name: /^Maximum to skip/ })
  const vocals = page.getByRole('checkbox', { name: 'Avoid overlapping voices' })
  await expect(limit).toHaveValue('45')
  await limit.fill('35')
  await vocals.check()
  const backup = page.getByRole('combobox', { name: /^Emergency playlist/ })
  const album = page.getByLabel('Same album')
  const genre = page.getByLabel('Same genre')
  const align = page.getByRole('checkbox', { name: /^Aim for the top of the hour/ })
  await expect(album).toHaveValue('0')
  await expect(genre).toHaveValue('0')
  await album.fill('20')
  await genre.fill('5')
  await align.check()
  await backup.selectOption({ index: 1 })
  await planning.fill('8')
  await bass.check()
  await votes.check()
  await page.getByLabel('Minimum votes per song').fill('10')
  await button('Add energy curve').click()
  await expect(page.getByRole('slider', { name: /^Starting energy/ })).toHaveValue('4')
  await expect(page.getByRole('slider', { name: /^Ending energy/ })).toHaveValue('8')
  const mix = page.getByRole('checkbox', { name: /^Mix by tempo, key and energy/ })
  const tempo = page.getByRole('slider', { name: /^Tempo difference/ })
  await expect(mix).not.toBeChecked()
  await expect(tempo).toHaveCount(0)
  await mix.check()
  await tempo.fill('8')
  const beats = page.getByRole('checkbox', { name: /^Match beats/ })
  await expect(beats).not.toBeChecked()
  await beats.check()
  const beatMode = page.getByRole('combobox', { name: /^Beat matching mode/ })
  await expect(beatMode).toHaveValue('smart')
  await beatMode.selectOption('dj')
  await expect(page.getByText('hardly time to match')).toHaveCount(0)
  await page.getByRole('slider', { name: /^Crossfade/ }).fill('2')
  await expect(page.getByText('hardly time to match')).toBeVisible()
  await page.getByRole('slider', { name: /^Crossfade/ }).fill('4')
  await expect(page.getByText('Tempo difference: 8 %')).toBeVisible()
  await button('Save').click()
  await expect(button('Save')).toHaveCount(0)
  await page.reload()
  await expect(mix).toBeChecked()
  await expect(tempo).toHaveValue('8')
  await expect(beats).toBeChecked()
  await expect(beatMode).toHaveValue('dj')
  await expect(bass).toBeChecked()
  await expect(planning).toHaveValue('8')
  await expect(entry).toHaveValue('smart')
  await expect(learn).toBeChecked()
  await expect(limit).toHaveValue('35')
  await expect(vocals).toBeChecked()
  await expect(album).toHaveValue('20')
  await expect(genre).toHaveValue('5')
  await expect(align).toBeChecked()
  await expect(backup.locator('option:checked')).toContainText('Day')
  await expect(page.getByLabel('Minimum votes per song')).toHaveValue('10')
  await expect(page.getByRole('slider', { name: /^Ending energy/ })).toHaveValue('8')

  // Up next says what fits together.
  const { tracks } = await (await page.request.get('/api/v1/tracks?search=concert')).json()
  expect(tracks[0].title).toBe('Concert pitch')
  const correct = async (
    data: { bpm?: number; key?: string; energy?: number },
    id = tracks[0].id,
  ) => {
    const path = `/api/v1/tracks/${id}/rhythm`
    const answer = await page.request.put(path, { headers: { 'X-RustyCast': '1' }, data })
    expect(answer.ok()).toBe(true)
  }
  await correct({ bpm: 123.6, key: '8A', energy: 6.8 })
  await go('On air')
  const song = page.locator('ol > li', { hasText: 'Concert pitch' }).first()
  await expect(song.getByTitle('BPM')).toHaveText('124')
  await expect(song.getByTitle('A minor')).toHaveText('8A (A minor)')
  await expect(song.getByTitle('Energy')).toHaveText('E7')
  await expect(
    page
      .locator('ol > li')
      .filter({ hasText: /Clean handoff|Crossfade|On the beat/ })
      .first(),
  ).toBeVisible()
  await expect(page.getByText('Scheduled energy target')).toHaveCount(0)
  const preview = page.getByRole('button', { name: /^Preview transition into/ }).nth(1)
  await preview.click()
  const bar = page.getByRole('region', { name: /^Preview transition into/ })
  await expect(bar.getByRole('button', { name: 'Stop preview' })).toBeVisible()
  await expect(button('Stop preview')).toHaveCount(0, { timeout: 15000 })
  await expect(page.getByText(/Could not preview/)).toHaveCount(0)
  // The short fixtures have no beat grid. A real transition should increment
  // the same diagnostic that the queue shows, independently of the preview.
  const stats = page.locator('details').filter({ hasText: 'Beats aligned' })
  await expect(stats.locator('summary')).toContainText('0 of', { timeout: 20000 })
  await stats.locator('summary').click()
  await expect(stats.getByText('Missing analysis or unstable beats')).toBeVisible()
  await expect(stats.locator('dd').first()).toContainText('100 %')
  await expect(stats.locator('summary')).toContainText('DJ')
  await stats.getByRole('button', { name: /^Smart/ }).click()
  await expect(stats.getByRole('heading')).toContainText('No transitions yet')
  await expect(stats.locator('dd')).toHaveCount(0)
  await stats.getByRole('button', { name: /^DJ/ }).click()
  await expect(stats.locator('dd').first()).toContainText('100 %')
  // So does the song on air. All of them, because the next one may begin at any time.
  const all = (await (await page.request.get('/api/v1/tracks')).json()).tracks
  const correctAll = async (data: { bpm?: number; key?: string; energy?: number }) => {
    for (const { id } of all) await correct(data, id)
  }
  await correctAll({ bpm: 123.6, key: '8A', energy: 6.8 })
  const values = /124 BPM · 8A \(A minor\) · Energy 7/
  const onAir = page.getByRole('region', { name: 'Now playing' })
  await expect(onAir).toContainText(values, { timeout: 15_000 })
  await page.getByRole('link', { name: 'Overview' }).click()
  await expect(page.locator('main li').first()).toContainText(values)
  // The version of the server is always in sight.
  await expect(page.getByRole('navigation', { name: 'Menu' })).toContainText(
    /RustyCast Version \d+\.\d+\.\d+/,
  )
  await go('Music library')
  await expect(
    button(/^Tone 262/)
      .or(page.getByRole('row', { name: /Tone 262/ }))
      .first(),
  ).toBeVisible()
  await expect(page.getByRole('row', { name: /Tone 262/ })).toContainText('A minor')
  await page
    .getByRole('link', { name: /^Lobby/ })
    .first()
    .click()
  await correctAll({})
  await correct({ bpm: 123.6, key: '8A', energy: 6.8 })
  // These short tones lack a grid. Exercise a matched pair under an energy curve.
  await page.route('**/api/v1/stations/*/queue*', async (route) => {
    const answer = await route.fetch()
    const songs = await answer.json()
    await route.fulfill({
      response: answer,
      json: songs.map((x: object, i: number) =>
        i === 1
          ? {
              ...x,
              beat_match: true,
              reason: 'harmony',
              energy: 7.2,
              selection: { energy: 7.2, target: 7.5, tempo: true, key: true, energy_fit: false },
            }
          : { ...x, beat_match: false },
      ),
    })
  })
  await page.reload()
  const signs = page.locator('ol > li').getByTitle('Comes in with matched beats')
  await expect(signs).toHaveCount(1)
  await expect(page.locator('ol > li').nth(1)).toContainText(
    'Energy 7.2 · Target 7.5 · Tempo and key fit',
  )
  await expect(
    page
      .locator('ol > li')
      .nth(1)
      .getByTitle(/matched beats/),
  ).toBeVisible()
  await page.unroute('**/api/v1/stations/*/queue*')
  await correct({})
})

test('a mood is chosen for the station', async () => {
  const dialog = page.getByRole('dialog')
  const playlists = page.getByRole('navigation').getByRole('link', { name: 'Playlists' })
  await playlists.click()
  await page.getByRole('link', { name: /^Day/ }).click()
  await button('Settings').click()
  await dialog.getByLabel('Moods').fill('Calm, calm, Morning')
  await dialog.getByRole('button', { name: 'Save' }).click()
  await expect(dialog).toHaveCount(0)
  await playlists.click()
  await expect(page.getByRole('link', { name: /^Day.*Calm, Morning/ })).toBeVisible()
  await button('New playlist').click()
  await dialog.getByLabel('Name').fill('Loud')
  await button('Add mood: Calm').click()
  await expect(dialog.getByLabel('Moods')).toHaveValue('Calm')
  await dialog.getByLabel('Moods').fill('Party')
  await dialog.getByRole('button', { name: 'Save' }).click()
  await expect(dialog).toHaveCount(0)
  await go('On air')
  const mood = page.getByRole('combobox', { name: 'Mood' })
  await expect(mood.getByRole('option')).toHaveText(['All moods', 'Calm', 'Morning', 'Party'])
  await mood.selectOption('Morning')
  await page.reload()
  await expect(mood).toHaveValue('Morning')
  await mood.selectOption({ label: 'All moods' })
  await expect(mood).toHaveValue('')
  // The other tests expect one playlist.
  await playlists.click()
  await page.getByRole('link', { name: /^Loud/ }).click()
  await button('Settings').click()
  await dialog.getByRole('button', { name: 'Delete' }).click()
  await page.getByRole('dialog').last().getByRole('button', { name: 'Delete' }).last().click()
  await playlists.click()
  await expect(page.getByRole('link', { name: /^Loud/ })).toHaveCount(0)
})

test('songs get moods on their own, and people correct them', async () => {
  const dialog = page.getByRole('dialog')
  const row = page.getByRole('row', { name: /Tone 262/ })
  await go('Music library')
  await button(/^Tone 262/).dblclick()
  await dialog.getByRole('spinbutton', { name: 'Energy' }).fill('8.4')
  await dialog.getByRole('button', { name: 'Save values' }).click()
  await expect(dialog.getByText('Corrected by hand, begins with 8.4')).toBeVisible()
  await dialog.getByRole('button', { name: 'Close' }).click()

  await page.getByRole('button', { name: 'Moods', exact: true }).click()
  await expect(dialog.getByText('There are no moods yet.')).toBeVisible()
  await dialog.getByRole('button', { name: 'Add examples' }).click()
  await expect(dialog.getByRole('listitem')).toHaveCount(4)
  await expect(dialog.getByRole('listitem').last()).toContainText('1 tracks · Energy 7–10')
  await dialog.getByRole('button', { name: 'Change mood: Party' }).click()
  await dialog.getByLabel('From').first().fill('9')
  await expect(dialog.getByText('Songs that get it: 0 tracks')).toBeVisible()
  await dialog.getByLabel('From').first().fill('8')
  await expect(dialog.getByText('Songs that get it: 1 tracks')).toBeVisible()
  await expect(dialog.getByRole('status')).toContainText('Tone 262')
  await dialog.getByRole('button', { name: 'Save' }).click()
  await expect(dialog.getByRole('listitem').last()).toContainText('Energy 8–10')
  await dialog.getByRole('button', { name: 'New mood' }).click()
  await dialog.getByLabel('Name').fill('Romantic')
  await expect(dialog.getByText('you choose the songs by hand')).toBeVisible()
  await dialog.getByRole('button', { name: 'Save' }).click()
  await expect(dialog.getByRole('listitem').last()).toContainText('only by hand')
  await dialog.getByRole('button', { name: 'Close' }).click()
  await expect(row).toContainText('Party')

  // By hand in one song, and in several.
  await button(/^Tone 262/).dblclick()
  const moods = dialog.getByRole('region', { name: 'Moods' })
  await moods.getByRole('button', { name: 'Romantic' }).click()
  await moods.getByRole('button', { name: 'Party' }).click()
  await expect(moods.getByRole('button', { name: 'Party' })).toHaveAttribute(
    'aria-pressed',
    'false',
  )
  await expect(moods.getByRole('button', { name: /Romantic.*by hand/ })).toHaveAttribute(
    'aria-pressed',
    'true',
  )
  await dialog.getByRole('button', { name: 'Close' }).click()
  await expect(row).toContainText('Romantic')
  await expect(row).not.toContainText('Party')
  await row.getByRole('checkbox').check()
  await page.getByRole('toolbar').getByRole('button', { name: 'Correct moods' }).click()
  await dialog.getByLabel('Party').selectOption('Back to automatic')
  await dialog.getByRole('button', { name: 'Save' }).click()
  await expect(dialog).toHaveCount(0)
  await expect(row).toContainText('Party')
  await page.getByRole('toolbar').getByRole('button', { name: 'Cancel' }).click()

  await button('Filters').click()
  await page.getByRole('combobox', { name: 'Mood' }).selectOption('Romantic')
  await expect(page.getByRole('row')).toHaveCount(2)
  await button(/^Clear$/).click()
  await button('Filters').click()

  // In a rule, and as a suggestion for the mood of a playlist.
  await page.getByRole('link', { name: 'Lobby' }).first().click()
  await page.getByRole('link', { name: 'Playlists' }).last().click()
  await page.getByRole('link', { name: /Day/ }).click()
  const rules = page.getByRole('form', { name: 'Rules' })
  await rules.getByLabel('Add rule').selectOption('Mood')
  await rules.getByRole('combobox', { name: 'Mood' }).selectOption('Party')
  await expect(rules.getByText('Fulfil all rules: 1 tracks')).toBeVisible()
  await rules.getByRole('button', { name: 'Save' }).click()
  await expect(rules.getByRole('button', { name: 'Save' })).toHaveCount(0)
  await button('Settings').click()
  await expect(dialog.getByRole('button', { name: 'Add mood: Romantic' })).toBeVisible()
  await dialog.getByRole('button', { name: 'Close' }).click()

  // A mood that a playlist needs stays. The other tests expect songs without moods.
  await go('Music library')
  await page.getByRole('button', { name: 'Moods', exact: true }).click()
  const remove = async (name: string) => {
    await dialog.getByRole('button', { name: `Change mood: ${name}` }).click()
    await dialog.first().getByRole('button', { name: 'Delete' }).click()
    await dialog.last().getByRole('button', { name: 'Delete' }).last().click()
  }
  await remove('Party')
  await expect(page.getByText('a rule of the playlist `Day` uses this mood')).toBeVisible()
  // The browser reports the refused request as well.
  expect(problems.splice(0)).toEqual([expect.stringContaining('409')])
  await dialog.getByRole('button', { name: 'Close' }).click()
  await page.getByRole('link', { name: 'Lobby' }).first().click()
  await page.getByRole('link', { name: 'Playlists' }).last().click()
  await page.getByRole('link', { name: /Day/ }).click()
  await button('Remove rule: Mood').click()
  await rules.getByRole('button', { name: 'Save' }).click()
  await expect(rules.getByRole('button', { name: 'Save' })).toHaveCount(0)
  await go('Music library')
  await page.getByRole('button', { name: 'Moods', exact: true }).click()
  for (const name of ['Party', 'Lively', 'Soft', 'Calm', 'Romantic']) {
    await remove(name)
    await expect(dialog.getByRole('button', { name: `Change mood: ${name}` })).toHaveCount(0)
  }
  await expect(dialog.getByText('There are no moods yet.')).toBeVisible()
  await dialog.getByRole('button', { name: 'Close' }).click()
  await button(/^Tone 262/).dblclick()
  await dialog
    .getByRole('form', { name: 'Tempo, key and energy' })
    .getByRole('button', { name: 'Back to automatic' })
    .click()
  await expect(dialog.getByText('From 1, very calm, to 10')).toBeVisible()
  await dialog.getByRole('button', { name: 'Close' }).click()
})

test('files are managed like on a computer', async () => {
  await go('Music library')
  const row = (name: RegExp) => page.getByRole('row', { name })
  const tree = page.getByRole('navigation', { name: 'Folders' })
  const naming = page.getByRole('textbox', { name: 'Name' })
  await button('New folder').click()
  await naming.fill('Mornings')
  await naming.press('Enter')
  await expect(row(/^Mornings/)).toBeVisible()
  await button('New folder').click()
  await naming.fill('Soft')
  await naming.press('Enter')
  await expect(tree.getByRole('button', { name: 'Soft', exact: true })).toBeVisible()

  // Several tracks at once, and then the folder into the other one
  await row(/Tone 220/).click()
  await row(/Tone 330/).click({ modifiers: ['Shift'] })
  await expect(page.getByText('3 selected')).toBeVisible()
  await row(/Tone 262/).dragTo(row(/^Soft/))
  await expect(page.getByText('3 moved to “Soft”')).toBeVisible()
  await expect(row(/^Soft/)).toContainText('3 tracks')
  await expect(row(/Tone/)).toHaveCount(3)
  await button('Undo').click()
  await expect(row(/Tone/)).toHaveCount(6)

  // Several names at once. The numbers follow the order shown, not that of the clicks.
  const select = async () => {
    await page.keyboard.press('Escape')
    await row(/Tone 330/).click()
    await row(/Tone 220/).click({ modifiers: ['ControlOrMeta'] })
    await row(/Tone 262/).click({ modifiers: ['ControlOrMeta'] })
  }
  const names = page.getByRole('dialog', { name: 'Rename' })
  const field = names.getByLabel('File names')
  const apply = names.getByRole('button', { name: /^Rename/ })
  const before = names.locator('tbody td:nth-child(1)')
  const after = names.locator('tbody td:nth-child(2)')
  const numbered = (first: number) =>
    ['220', '262', '330'].map((hz, i) => `${String(first + i).padStart(2, '0')}Tone ${hz}.wav`)
  const asked: boolean[] = []
  page.on('request', (r) => {
    if (r.url().endsWith('/api/v1/tracks/names')) asked.push(r.postDataJSON().dry_run)
  })
  /** Holds back the next requests to an address until they are released. */
  const hold = async (url: string) => {
    let release = () => {}
    const held = new Promise<void>((done) => (release = done))
    await page.route(url, async (route) => {
      await held
      await route.continue()
    })
    return async () => {
      release()
      await page.unrouteAll({ behavior: 'wait' })
    }
  }
  const PREVIEW = '**/api/v1/tracks/names'

  await select()
  await page.keyboard.press('F2')
  await field.fill('{title}')
  await field.press('Home')
  await names.getByRole('button', { name: 'Insert: Number' }).click()
  await expect(field).toHaveValue('{n}{title}')
  await expect(after).toHaveText(numbered(1))
  // Nothing is applied that has not been seen.
  let release = await hold(PREVIEW)
  asked.length = 0
  await field.fill('{n} {title}')
  await expect(apply).toHaveAttribute('aria-disabled', 'true')
  await field.press('Enter')
  await release()
  await expect(names.getByRole('cell', { name: '01 Tone 220.wav' })).toBeVisible()
  expect(asked).toEqual([true])
  // A refused format says why, and cannot be applied either.
  await field.fill('{album}')
  await expect(names.getByRole('status')).toContainText('needs the number or the title')
  await expect(apply).toHaveAttribute('aria-disabled', 'true')
  expect(problems.splice(0)).toEqual([expect.stringContaining('422')])
  await field.fill('{n}{title}')

  // Another first number. One that is not allowed stops the form, and shows no other error.
  const first = names.getByLabel('First number')
  await first.fill('8')
  await expect(after).toHaveText(numbered(8))
  await first.fill('-1.5')
  await expect(after).toHaveText(numbered(0))
  await expect(names.getByRole('status')).toBeEmpty()
  asked.length = 0
  await apply.click()
  expect(await first.evaluate((e: HTMLInputElement) => e.validity.valid)).toBe(false)
  await expect(names).toBeVisible()
  expect(asked).toEqual([])
  await first.fill('100000')
  await expect(after.first()).toHaveText('099999Tone 220.wav')
  await first.fill('1')
  await expect(after).toHaveText(numbered(1))

  // Somebody else changes the library: the preview is asked again.
  const found = await page.request.get('/api/v1/tracks?search=Tone%20330')
  const track = (await found.json()).tracks[0].id
  const rename = (name: string) =>
    page.request.put(`/api/v1/tracks/${track}/name`, {
      headers: { 'X-RustyCast': '1' },
      data: { name },
    })
  release = await hold(PREVIEW)
  await rename('Other.wav')
  await expect(apply).toHaveAttribute('aria-disabled', 'true')
  await expect(before).toHaveText(['Tone 220.wav', 'Tone 262.wav', 'Tone 330.wav'])
  await release()
  await expect(before).toHaveText(['Tone 220.wav', 'Tone 262.wav', 'Other.wav'])
  await expect(apply).toHaveAttribute('aria-disabled', 'false')
  await rename('Tone 330.wav')
  await expect(before).toHaveText(['Tone 220.wav', 'Tone 262.wav', 'Tone 330.wav'])

  // Of very many files, those with a problem are seen first.
  await page.route(PREVIEW, (route) =>
    route.fulfill({
      json: Array.from({ length: 205 }, (_, i) => ({
        track: i,
        from: `${i}.wav`,
        to: i < 204 ? `new ${i}.wav` : `${i}.wav`,
        problem: i < 204 ? null : 'the file has changed since then',
      })),
    }),
  )
  await field.fill('{title}')
  await expect(after.first()).toHaveText('The file has changed since then')
  await expect(before.first()).toHaveText('204.wav')
  await expect(before).toHaveCount(200)
  await expect(names.getByText('And 5 more')).toBeVisible()
  await page.unroute(PREVIEW)
  // What could not be renamed is said with its reason, for some of them.
  await page.route(PREVIEW, (route) =>
    route.fulfill({
      json: Array.from({ length: 8 }, (_, i) => ({
        track: i,
        from: `${i}.wav`,
        to: i ? `${i}.wav` : 'new.wav',
        problem: i ? 'the file has changed since then' : null,
      })),
    }),
  )
  await field.fill('{title} ')
  await expect(apply).toHaveText('Rename (1)')
  await apply.click()
  await expect(names).toHaveCount(0)
  const reasons = [1, 2, 3, 4, 5].map((i) => `${i}.wav (The file has changed since then)`)
  const message = `Could not be changed: ${reasons.join('; ')}; And 2 more`
  await expect(page.getByText(message, { exact: true })).toBeVisible()
  await page.unroute(PREVIEW)
  await select()

  // Closed while the files are renamed: what was opened since stays, and all is reported.
  await row(/Tone 262/).click({ button: 'right' })
  await page.getByRole('menuitem', { name: 'Rename' }).click()
  await field.fill('{n}{title}')
  await expect(after).toHaveText(numbered(1))
  release = await hold(PREVIEW)
  await apply.click()
  await page.keyboard.press('Escape')
  await expect(names).toHaveCount(0)
  await row(/Tone 262/).click({ button: 'right' })
  await page.getByRole('menuitem', { name: 'Move to', exact: true }).click()
  const move = page.getByRole('dialog', { name: 'Move to' })
  await expect(move).toBeVisible()
  await release()
  await expect(page.getByText('3 files renamed')).toBeVisible()
  await expect(page.getByText('01Tone 220.wav')).toBeVisible()
  await expect(move).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(move).toHaveCount(0)
  // One request gives all of them their names back.
  const sent: string[] = []
  const note = (r: Request) => {
    const path = new URL(r.url()).pathname
    // The library also uses POST to look up playlist membership after a refresh.
    if (r.method() === 'POST' && path === '/api/v1/library/playlists') return
    if (r.method() !== 'GET') sent.push(path)
  }
  page.on('request', note)
  await button('Undo').click()
  await expect(page.getByText('01Tone 220.wav')).toHaveCount(0)
  await expect(page.getByText('Undone')).toBeVisible()
  page.off('request', note)
  expect(sent).toEqual(['/api/v1/tracks/names/undo'])
  await expect(row(/Tone/)).toHaveCount(6)

  // A file that has changed since then keeps its name, and is named.
  await select()
  await page.keyboard.press('F2')
  await field.fill('{n}{title}')
  await apply.and(names.getByRole('button', { name: 'Rename (3)' })).click()
  await expect(names).toHaveCount(0)
  await expect(page.getByText('01Tone 220.wav')).toBeVisible()
  await row(/Tone 220/).click({ button: 'right' })
  await page.getByRole('menuitem', { name: 'Rename' }).click()
  await naming.fill('Kept.wav')
  await naming.press('Enter')
  await expect(page.getByText('Kept.wav')).toBeVisible()
  // Without an answer, it can be tried again.
  const UNDO = '**/api/v1/tracks/names/undo'
  await page.route(UNDO, (route) => route.abort())
  await button('Undo').click()
  await expect(page.getByText('The server does not answer')).toBeVisible()
  await page.unroute(UNDO)
  expect(problems.splice(0)).toEqual([expect.stringContaining('ERR_FAILED')])
  await expect(page.getByText('Undone')).toHaveCount(0)
  await button('Undo').click()
  const said = 'Could not be changed: 01Tone 220.wav (The file has changed since then)'
  await expect(page.getByText(said, { exact: true })).toBeVisible()
  await expect(page.getByText('02Tone 262.wav')).toHaveCount(0)
  await expect(page.getByText('03Tone 330.wav')).toHaveCount(0)
  // Nothing says that all of it went back. That would be said after the list is loaded.
  await page.waitForTimeout(500)
  expect(await page.getByText('Undone').count()).toBe(0)
  await row(/Tone 220/).click({ button: 'right' })
  await page.getByRole('menuitem', { name: 'Rename' }).click()
  await naming.fill('Tone 220.wav')
  await naming.press('Enter')
  await expect(page.getByText('Kept.wav', { exact: true })).toHaveCount(0)
  await page.keyboard.press('Escape')
  await expect(row(/Tone/)).toHaveCount(6)
  await row(/Tone 220/).dragTo(tree.getByRole('button', { name: 'Soft', exact: true }))
  await row(/^Soft/).dragTo(row(/^Mornings/))
  await expect(row(/^Soft/)).toHaveCount(0)
  await row(/^Mornings/).dblclick()
  await row(/^Soft/).dblclick()
  await expect(page).toHaveURL(/folder=Mornings%2FSoft$/)
  await expect(row(/Tone 220/)).toBeVisible()

  // The menu, and the way back over the path
  await row(/Tone 220/).click({ button: 'right' })
  await page.getByRole('menuitem', { name: 'Rename' }).click()
  await naming.fill('Low.wav')
  await naming.press('Enter')
  await expect(page.getByText('Low.wav')).toBeVisible()
  const path = page.getByRole('navigation', { name: 'Where you are' })
  await row(/Tone 220/).dragTo(path.getByRole('button', { name: 'Main folder' }))
  await expect(page.getByText('This folder is empty')).toBeVisible()
  await page.goBack()
  await expect(page).toHaveURL(/folder=Mornings$/)
  await row(/^Soft/).click()
  await page.keyboard.press('Delete')
  await expect(row(/^Soft/)).toHaveCount(0)
  await page.keyboard.press('Backspace')
  await expect(row(/Low.wav/)).toBeVisible()

  // Only for some stations
  await row(/^Mornings/).click({ button: 'right' })
  await page.getByRole('menuitem', { name: 'Stations that use it' }).click()
  await page.getByLabel('Only these stations').check()
  await page.getByRole('dialog').getByLabel('Lobby').check()
  await button('Save').click()
  await expect(row(/^Mornings/)).toContainText('Lobby')
})

test('a playlist is shared with another station', async () => {
  await button('New station').click()
  const dialog = page.getByRole('dialog')
  await dialog.getByLabel('Name').fill('Garden')
  await button('Create').click()
  await expect(page).toHaveURL(/playlists$/)
  await page.getByRole('link', { name: /^Lobby/ }).click()
  await page.getByRole('navigation').getByRole('link', { name: 'Playlists' }).click()
  await page.getByRole('link', { name: /^Day/ }).click()
  const rules = page.getByRole('form', { name: 'Rules' })
  await rules.getByLabel('Add rule').selectOption('Year')
  await rules.getByLabel('To').fill('1999')
  await rules.getByRole('button', { name: 'Save' }).click()
  await expect(rules.getByRole('button', { name: 'Save' })).toHaveCount(0)
  await button('Share').click()
  await button('Share: Garden').click()
  await dialog.getByRole('link', { name: 'Day' }).click()
  await expect(page.getByText('Plays the tracks of “Day” from Lobby')).toBeVisible()
  await expect(page.getByRole('main').getByText('Concert pitch')).toBeVisible()
  await expect(button('Add tracks')).toHaveCount(0)
  // Its rules can be seen, but only changed at the original.
  await expect(rules.getByLabel('To')).toHaveValue('1999')
  await expect(rules.getByLabel('To')).toBeDisabled()
  await expect(rules.getByRole('button')).toHaveCount(0)
  await button('Make an independent copy').click()
  await expect(rules.getByLabel('To')).toBeEnabled()
  await expect(button('Add tracks')).toBeVisible()
  await expect(page.getByRole('main').getByText('Concert pitch')).toBeVisible()
  await page.getByRole('link', { name: /^Lobby/ }).click()
})

test('programs and clockwheels are moved in the week with the mouse', async () => {
  await go('Schedule')
  await button('New program').click()
  const dialog = page.getByRole('dialog')
  await dialog.getByLabel('Name').fill('Breakfast')
  await button('Save').click()
  await go('Schedule')
  const blocks = (name: RegExp) => page.getByRole('group').getByRole('button', { name })
  await expect(blocks(/^Breakfast, 08:00–12:00/)).toHaveCount(7)
  await button('New clockwheel').click()
  await dialog.getByLabel('Name').fill('Evening')
  await button('Add step').click()
  await button('Add hours').click()
  await button('Save').click()
  await expect(blocks(/^Evening/)).toHaveCount(7)

  const lists = page.getByRole('complementary', { name: 'Playlists' })
  const middle = async (item: Locator) => {
    const box = (await item.boundingBox())!
    return { x: box.x + box.width / 2, y: box.y + box.height / 2 }
  }
  async function drag(item: Locator, to: { x: number; y: number }) {
    const from = await middle(item)
    await page.mouse.move(from.x, from.y)
    await page.mouse.down()
    await page.mouse.move(to.x, to.y, { steps: 5 })
    await page.mouse.up()
  }
  // The wheel lies on top of the other program. One hour is 46 pixels high.
  const wheel = blocks(/^Evening/).first()
  // The calendar opens at the present hour, and scrolls while something is dragged at its edge.
  await wheel.evaluate((e) => e.scrollIntoView({ block: 'center' }))
  const place = await middle(wheel)
  await drag(wheel, { x: place.x, y: place.y + 46 })
  await page.getByRole('menuitem', { name: 'On all its days' }).click()
  await expect(blocks(/^Evening, 09:00–13:00/)).toHaveCount(7)
  await drag(wheel, { x: place.x, y: place.y + 92 })
  await page.getByRole('menuitem', { name: 'Only on Monday' }).click()
  await expect(blocks(/^Evening, 09:00–13:00/)).toHaveCount(6)
  await expect(blocks(/^Evening, 10:00–14:00/)).toHaveCount(1)
  await button('Undo').click()
  await expect(blocks(/^Evening, 09:00–13:00/)).toHaveCount(7)

  // Its hours go to another list, and it is left without any.
  await drag(wheel, await middle(lists.getByRole('button', { name: /^Breakfast/ })))
  await page.getByRole('menuitem', { name: 'On all its days' }).click()
  await expect(blocks(/^Breakfast, 09:00–13:00/)).toHaveCount(7)
  await expect(blocks(/^Evening/)).toHaveCount(0)
  await expect(page.getByText('no longer plays by itself')).toBeVisible()
  await button('Undo').click()
  await expect(blocks(/^Evening/)).toHaveCount(7)

  // Without a mouse, a dialog does the same.
  await wheel.press('Enter')
  await dialog.getByLabel('From').fill('18:00')
  await dialog.getByLabel('Until').fill('22:00')
  await button('Save').click()
  await expect(blocks(/^Evening, 18:00–22:00/)).toHaveCount(7)

  // More hours than a playlist has music for need a second look.
  await blocks(/^Evening/)
    .first()
    .press('Enter')
  const list = dialog.getByRole('combobox', { name: /^Playlist/ })
  await list.selectOption({ label: 'Day' })
  await expect(dialog.getByText('Lasts 1 min')).toBeVisible()
  await expect(dialog.getByText('Plays 4 h 0 min on the same day')).toBeVisible()
  await button('Save').click()
  await button('Only at its hours').click()
  await expect(page.getByText('“Day” lasts 1 min, but it would play 4 h 0 min')).toBeVisible()
  await button('Cancel').last().click()
  await expect(list).toBeVisible()
  await button('Save').click()
  await button('Only at its hours').click()
  await button('Schedule anyway').click()
  await expect(blocks(/^Day, 18:00–22:00/)).toHaveCount(7)
  await expect(blocks(/^Evening/)).toHaveCount(0)
  await button('Undo').click()
  await expect(blocks(/^Evening/)).toHaveCount(7)

  await page.getByRole('button', { name: 'Day', exact: true }).click()
  await expect(blocks(/^Evening/)).toHaveCount(1)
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

test('guests ask for missing songs and rate what they hear', async ({ browser }) => {
  await go('Settings')
  await page.getByLabel('Accept songs that are missing').check()
  await page.getByLabel('Let listeners rate songs').check()
  await button('Save').click()
  await expect(page.getByText('Saved', { exact: true })).toBeVisible()

  const guest = await browser.newPage({ viewport: { width: 375, height: 700 } })
  await guest.goto('/p/lobby')
  const dislike = guest.getByRole('button', { name: 'I do not like it' })
  await dislike.click()
  await expect(dislike).toHaveAttribute('aria-pressed', 'true')
  await guest.getByRole('button', { name: 'Request a song' }).click()
  await guest.getByLabel('Search by title').fill('Imagine')
  await guest.getByRole('button', { name: 'Not here? Ask for it' }).click()
  await expect(guest.getByRole('textbox', { name: 'Title' })).toHaveValue('Imagine')
  await guest.getByRole('textbox', { name: 'Artist' }).fill('John Lennon')
  await guest.getByRole('textbox', { name: /^Note/ }).fill('The version of 1971')
  await guest.getByRole('button', { name: 'Send' }).click()
  await expect(guest.getByText('Being looked for')).toBeVisible()

  await go('Requests')
  const wishes = page.getByRole('region', { name: 'To be found' })
  await expect(wishes.getByText('The version of 1971')).toBeVisible()
  await wishes.getByRole('button', { name: 'We have it' }).click()
  const dialog = page.getByRole('dialog', { name: 'Which one is “Imagine”?' })
  await dialog.getByRole('searchbox').fill('tone 220')
  await dialog.getByRole('button', { name: /^Add/ }).click()
  await expect(wishes.getByText('Added', { exact: true })).toBeVisible()
  await expect(guest.getByText('Added', { exact: true })).toBeVisible({ timeout: 15_000 })
  await guest.close()

  await go('Music library')
  await page.getByText('Disliked', { exact: true }).first().click()
  const row = page.getByRole('row').filter({ has: page.getByRole('group', { name: 'Votes' }) })
  await expect(row).toHaveCount(1)
  // The guest and the administrator.
  await row.getByRole('button', { name: /^I do not like it: .* \(1\)$/ }).click()
  await expect(row.getByRole('button', { name: /^I do not like it: .* \(2\)$/ })).toBeVisible()
  await page.goto('/')
  await page.getByRole('link', { name: /Lobby/ }).first().click()
  await expect(page.getByRole('group', { name: 'Votes' })).toBeVisible()
  // Until the queue is there, its place has a link with this name as well.
  await page.getByRole('navigation').getByRole('link', { name: 'Playlists' }).click()
  await button('New playlist').click()
  const color = page.getByRole('group', { name: 'Color' })
  await expect(color.getByRole('button', { name: 'Automatic' })).toHaveAttribute(
    'aria-pressed',
    'true',
  )
  await color.getByLabel('Another color').fill('#123456')
  await expect(color.getByRole('button', { pressed: true })).toHaveCount(0)
  await color.scrollIntoViewIfNeeded()
  await color.getByRole('button', { name: 'Automatic' }).click()
  await page.keyboard.press('Escape')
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

/** Changes what is downloaded first, while nothing starts. */
async function arrangeQueue() {
  const box = page.getByLabel('Link or name of a song')
  const found = page.getByRole('region', { name: 'What was found' })
  await button('Pause').click()
  for (const link of ['playlist?list=PLmixed', 'watch?v=song0000002']) {
    await box.fill(`https://www.youtube.com/${link}`)
    await box.press('Enter')
    const all = found.getByRole('checkbox')
    await expect(all.first()).toBeVisible()
    for (const one of await found.getByRole('listitem').getByRole('checkbox').all())
      await one.check()
    await button(/^Download \(/).click()
    await expect(found).toHaveCount(0)
  }
  const groups = page.locator('main section[data-sort]')
  const titles = groups.getByRole('heading')
  await expect(titles).toHaveCount(2)
  await expect(titles.first()).toHaveText('Mixed')
  const second = (await titles.last().textContent())!.trim()

  // With the mouse.
  const grip = groups
    .last()
    .getByRole('button', { name: /^Change the order/ })
    .first()
  const [from, to] = [(await grip.boundingBox())!, (await groups.first().boundingBox())!]
  await page.mouse.move(from.x + 10, from.y + 10)
  await page.mouse.down()
  await page.mouse.move(from.x + 10, to.y + 15, { steps: 5 })
  await expect(page.locator('[data-drop=before]')).toBeVisible()
  await page.mouse.up()
  await expect(titles.first()).toHaveText(second)

  // Without it.
  const songs = groups.last().getByRole('listitem')
  const last = (await songs.last().locator('p').first().textContent())!
  await songs
    .last()
    .getByRole('button', { name: /^Change the order/ })
    .click()
  await page.getByRole('menuitem', { name: 'To the top' }).click()
  await expect(songs.first()).toContainText(last)

  await titles.last().getByRole('button').click()
  await expect(songs).toHaveCount(0)
  await page.reload()
  await expect(titles).toHaveCount(2)
  await expect(songs).toHaveCount(0)
  await page.setViewportSize({ width: 375, height: 800 })
  await titles.last().getByRole('button').click()
  await expect(songs).toHaveCount(3)
  await page.setViewportSize({ width: 1280, height: 800 })
  for (const n of [1, 0]) {
    await button(/^Cancel all/)
      .first()
      .click()
    await expect(titles).toHaveCount(n)
  }
  await button('Continue').click()
}

/** Downloads a playlist and one song of a search. The songs are tones of the fake yt-dlp. */
async function download() {
  await go('Downloads')
  const box = page.getByLabel('Link or name of a song')
  await box.fill('https://www.youtube.com/playlist?list=PLmixed')
  await box.press('Enter')
  const found = page.getByRole('region', { name: 'What was found' })
  await expect(found.getByRole('heading')).toHaveText('Mixed')
  await expect(found.getByText('1 left out')).toBeVisible()
  await expect(found.getByRole('checkbox', { name: 'Choose all' })).toBeChecked()
  await found.getByLabel('Format').selectOption('MP3')
  await found.getByLabel('Quality').selectOption('256 kbps')
  await found.getByLabel(/^Folder/).fill('New music')
  await found.getByLabel('In a folder of its own').check()
  await found.getByLabel('Add to playlist').selectOption('Day')
  await found.getByRole('button', { name: /^Correct the names: Band 4/ }).click()
  // Not by its label alone, because a button that inserts the title has it too.
  const title = found.getByRole('textbox', { name: 'Title' })
  // Without a title, nothing is sent, and the field to fill in is shown.
  await title.fill('')
  await found.getByRole('button', { name: /^Correct the names: Band 4/ }).click()
  await expect(title).toHaveCount(0)
  await button('Download (3)').click()
  await expect(title).toBeFocused()
  await expect(found.getByText('A song needs a title')).toBeVisible()
  await title.fill('Song four')
  await button('Download (3)').click()
  await expect(found).toHaveCount(0)
  await expect(page.getByText('Nothing is being downloaded')).toBeVisible({ timeout: 30_000 })

  await go('History')
  const rows = page.getByRole('main').getByRole('listitem')
  await expect(rows).toHaveCount(3)
  await expect(rows.getByText('Done')).toHaveCount(2)
  await expect(rows.getByText('Song four')).toBeVisible()
  const failed = rows.filter({ hasText: 'Failed' })
  await expect(failed).toContainText('It is private, deleted or not available in this country.')
  await expect(page.getByText('New music/Mixed')).toBeVisible()

  // What is there is not chosen again.
  await box.fill('Band 4')
  await button('Search').click()
  await expect(found.getByRole('heading')).toHaveText('Band 4')
  await expect(found.getByRole('checkbox', { checked: true })).toHaveCount(0)
  await box.fill('https://www.youtube.com/playlist?list=PLmixed')
  await box.press('Enter')
  await expect(found.getByRole('heading')).toHaveText('Mixed')
  await expect(found.getByText('In the library', { exact: true })).toHaveCount(2)
  await expect(found.getByRole('listitem').getByRole('checkbox', { checked: true })).toHaveCount(1)
  // The options are those of the last time.
  await expect(found.getByLabel('Format')).toHaveValue('mp3')
  await expect(found.getByLabel('Add to playlist')).toHaveValue('')
  await found.getByRole('button', { name: 'Close' }).click()

  // YouTube only has another recording of this one.
  await box.fill(`https://open.spotify.com/track/Fake${'9'.padStart(18, '0')}`)
  await box.press('Enter')
  await expect(found.getByRole('heading')).toContainText('Song 1 (Live)')
  await found.getByRole('button', { name: /^Correct the names/ }).click()
  await found.getByRole('textbox', { name: 'Title' }).fill('Never in the library')
  // The row says what the buttons are for.
  await expect(
    found.getByRole('button', { name: /^Correct the names.*Never in the/ }),
  ).toBeVisible()
  await expect(found.getByRole('link', { name: /Never in the library$/ })).toBeVisible()
  await button('Download (1)').click()
  const menu = page.getByRole('navigation', { name: 'Menu' })
  await expect(menu.getByRole('link', { name: /Downloads.*To choose/ })).toBeVisible()
  await page.getByRole('main').getByRole('link', { name: 'To choose' }).click()
  await expect(page.getByText('Which of these is it?')).toBeVisible()
  await button(/^This one: Band 1/).click()
  await expect(page.getByText('Nothing to choose.')).toBeVisible()
  await page.getByRole('main').getByRole('link', { name: 'History' }).click()
  // That video was downloaded before.
  await expect(rows.filter({ hasText: 'Song 1 (Live)' })).toContainText('Already in the library')

  // A playlist that is watched from now on.
  await box.fill('https://www.deezer.com/playlist/1')
  await box.press('Enter')
  await expect(found.getByRole('heading')).toHaveText('Catalogue of 1')
  await found.getByRole('button', { name: 'Watch', exact: true }).click()
  const form = page.getByRole('dialog', { name: 'Watch' })
  await expect(form.getByLabel('Leave them')).toBeChecked()
  await form.getByLabel('Look for new songs').selectOption('Every week')
  await form.getByLabel('Add to playlist').selectOption('Day')
  await expect(form.getByText('New songs can go on air')).toBeVisible()
  await form.getByRole('button', { name: 'Watch playlist' }).click()
  await expect(page.getByText('Songs seen: 1')).toBeVisible()
  await button('Check now: Catalogue of 1').click()
  await button('Pause: Catalogue of 1').click()
  await expect(page.getByText('Paused', { exact: true })).toBeVisible()
  await button('Change: Catalogue of 1').click()
  const edit = page.getByRole('dialog', { name: 'Catalogue of 1' })
  await edit.getByLabel('Look for new songs').selectOption('Every day')
  await edit.getByRole('button', { name: 'Save' }).click()
  await button('Resume: Catalogue of 1').click()
  await expect(page.getByText('Every day')).toBeVisible()
  await button('Stop watching: Catalogue of 1').click()
  await page.getByRole('dialog').getByRole('button', { name: 'Stop watching' }).click()
  await expect(page.getByText('No playlist is watched.')).toBeVisible()
  await page.getByRole('main').getByRole('link', { name: 'History' }).click()

  await arrangeQueue()

  await box.fill('https://www.youtube.com/watch?v=blocked0001')
  await box.press('Enter')
  await expect(page.getByText('The site wants no more requests from this server')).toBeVisible()
  // The browser reports the refused request as well.
  expect(problems.splice(0)).toEqual([expect.stringContaining('502')])
}

/** One recording with chapters, which are cut at once, and one with silence, which somebody checks. */
async function splitDownloads() {
  await go('Downloads')
  const box = page.getByLabel('Link or name of a song')
  const found = page.getByRole('region', { name: 'What was found' })
  await box.fill('https://www.youtube.com/watch?v=album000006')
  await box.press('Enter')
  await expect(found.getByText('3 songs inside')).toBeVisible()
  await found.getByRole('button', { name: 'Close' }).click()

  await box.fill('https://www.youtube.com/watch?v=tape0000007')
  await box.press('Enter')
  await found.getByLabel('Split long recordings into songs').check()
  await found.getByLabel('Only if longer than').fill('2')
  await found.getByLabel(/^How/).selectOption('Silence between songs')
  await found.getByLabel('Shortest song').fill('30')
  // The parts are named like other songs, until somebody wants something else.
  const names = found.getByRole('textbox', { name: 'File names', exact: true })
  const parted = found.getByLabel('File names of the parts')
  await names.fill('{title}')
  await expect(parted).toHaveValue('{title}')
  await parted.fill('{n} {title}')
  await names.fill('{artist} - {title}')
  await expect(parted).toHaveValue('{n} {title}')
  await found.getByLabel('Look at the parts first').uncheck()
  await found.getByLabel('Look at the parts first').check()
  await button('Download (1)').click()
  await expect(found).toHaveCount(0)
  await page.getByRole('link', { name: 'See the parts' }).click({ timeout: 30_000 })
  const parts = page.getByRole('region', { name: 'Parts' }).getByRole('listitem')
  await expect(parts).toHaveCount(3, { timeout: 30_000 })
  await expect(page.getByLabel('Replace the original')).toHaveCount(0)
  await page.getByLabel('Title, 1').fill('From a tape')
  await button('Cut 3 songs').click()
  await expect(page.getByText('The songs are in the library.')).toBeVisible({ timeout: 30_000 })
  await go('Downloads')
  await go('History')
  await expect(page.getByRole('main').getByRole('listitem').first()).toContainText('Done')
}

test('the download module is installed, gets cookies and is removed', async () => {
  await go('Administration')
  await go('Modules')
  const heading = page.getByRole('heading', { name: 'Downloader' })
  const confirm = (name: string) => page.getByRole('dialog').getByRole('button', { name }).click()
  await button(/^Install$/).click()
  await confirm('Install')
  await expect(page.getByText('2026.12.12').first()).toBeVisible({ timeout: 30_000 })
  // The button is gone, and the focus did not go back to the start of the page.
  await expect(heading).toBeFocused()

  const content = page.getByLabel('Content of cookies.txt')
  await content.fill('nonsense')
  await button('Save cookies').click()
  await expect(page.getByText('not a cookie file in Netscape format')).toBeVisible()
  // The browser reports the refused request as well.
  expect(problems.splice(0)).toEqual([expect.stringContaining('422')])
  const file = page.getByLabel('Choose cookies.txt')
  const upload = (buffer: Buffer) =>
    file.setInputFiles({ name: 'cookies.txt', mimeType: 'text/plain', buffer })
  // Too large for the server, so it is not even read.
  await upload(Buffer.alloc((1 << 20) + 1, 'x'))
  await expect(page.getByText('The file is larger than 1 MB')).toBeVisible()
  await expect(file).toHaveValue('')
  await expect(content).toHaveValue('')
  // Emptied at once, or choosing the corrected file of the same name would do nothing.
  await upload(Buffer.from('still nonsense'))
  await expect(content).toHaveValue('still nonsense')
  await expect(file).toHaveValue('')
  await button('Save cookies').click()
  await expect.poll(() => problems.length).toBe(1)
  expect(problems.splice(0)).toEqual([expect.stringContaining('422')])
  const line = ['.youtube.com', 'TRUE', '/', 'TRUE', '4000000000', 'LOGIN_INFO', 'x'].join('\t')
  await upload(Buffer.from(line))
  await expect(content).toHaveValue(line)
  await expect(file).toHaveValue('')
  await button('Save cookies').click()
  await expect(content).toHaveValue('')
  await expect(file).toHaveValue('')
  await expect(page.getByText(/^Saved on .*\d/)).toBeVisible()
  await button('Test cookies').click()
  await expect(page.locator('[popover]').getByText('YouTube accepts them.')).toBeVisible()

  await page.getByLabel('Seconds between downloads').fill('0')
  await button(/^Save$/).click()
  await expect(button(/^Save$/)).toBeDisabled()
  await download()
  await splitDownloads()

  // After the songs of before, there is no room for another one in this hour.
  await go('Administration')
  await go('Modules')
  await expect(page.getByLabel('Songs per hour from each site')).toHaveValue('150')
  await page.getByLabel('Songs per hour from each site').fill('1')
  await button(/^Save$/).click()
  await expect(button(/^Save$/)).toBeDisabled()
  await go('Downloads')
  const box = page.getByLabel('Link or name of a song')
  await box.fill('https://www.youtube.com/watch?v=song0000008')
  await box.press('Enter')
  await button('Download (1)').click()
  await expect(page.getByText('YouTube has reached the limit of songs per hour.')).toBeVisible()
  await button(/^Cancel all/).click()
  await expect(page.getByText('YouTube has reached the limit')).toHaveCount(0)

  await go('Administration')
  await go('Modules')
  await button('Remove module').click()
  await confirm('Remove module')
  await expect(button(/^Install$/)).toBeVisible({ timeout: 15_000 })
  await expect(heading).toBeFocused()
  await expect(page.getByRole('link', { name: 'Downloads', exact: true })).toHaveCount(0)
  // Back to the station, where the next test starts.
  await page.getByRole('link', { name: /^Lobby/ }).click()
})

// States that the fake releases cannot reach: the module answers and its events are made up here.
test('the module page answers where the administrator works', async ({ browser }) => {
  const context = await browser.newContext({ storageState: await page.context().storageState() })
  const view = await context.newPage()
  const errors: string[] = []
  view.on('pageerror', (e) => errors.push(e.message))
  view.on('console', (m) => m.type() === 'error' && errors.push(m.text()))

  type Status = components['schemas']['ModuleStatus']
  const version = (name: string) => ({ name, published_at: 0 })
  const tool = { tool: 'yt_dlp' as const, active: version('2026.12.20') }
  const kept = { ...tool, previous: version('2026.12.12') }
  const newer = version('2026.12.22')
  let status: Status = {
    state: 'ready',
    busy: false,
    channel: 'stable',
    system_ffmpeg: true,
    settings: { parallel: 1, wait: 10, hourly: 150, other_sites: false },
    tools: [{ ...kept, waiting: newer, update: newer }],
    problem: { code: 'checksum', message: 'from before' },
    cookies: {
      uploaded_at: 1,
      youtube: 'untested',
      sites: [{ site: 'youtube', logged_in: true }],
    },
  }
  let socket: WebSocketRoute | undefined
  await view.routeWebSocket(/\/api\/v1\/events/, (ws) => {
    socket = ws
    ws.connectToServer()
  })
  const sent: string[] = []
  let delay = 0
  await view.route('**/api/v1/modules/downloader**', async (route) => {
    const request = route.request()
    const path = new URL(request.url()).pathname.split('/modules/downloader')[1]
    if (request.method() !== 'GET') sent.push(`${request.method()} ${path}`)
    await new Promise((r) => setTimeout(r, delay))
    await route.fulfill({ json: status })
  })
  const emit = (change: Partial<Status>) => {
    status = { ...status, ...change }
    socket!.send(JSON.stringify({ type: 'module', module: status }))
  }
  /** A job from its start to its end. */
  const job = async (end: Partial<Status> = {}) => {
    emit({ busy: true, problem: null })
    await expect(view.getByRole('status').filter({ hasText: 'Working' })).toBeVisible()
    emit({ ...end, busy: false })
  }
  const click = (name: string | RegExp) => view.getByRole('button', { name }).click()
  const messages = view.locator('[popover]')
  const dismiss = async () => {
    while (await messages.count()) await messages.getByRole('button').first().click()
  }
  const badge = view.getByText('Update available')

  await view.goto('/admin/modules')
  // What was wrong before the page was opened is only written in it.
  await expect(view.getByText('The downloaded file is damaged')).toBeVisible()
  await expect(messages).toHaveCount(0)
  await expect(view.getByRole('alert')).toHaveCount(0)
  // The only newer version is the one that waits: nothing to announce.
  await expect(view.getByText('is installed, but YouTube')).toBeVisible()
  await expect(badge).toHaveCount(0)
  emit({ tools: [{ ...kept, update: newer }] })
  await expect(badge).toHaveCount(1)
  await expect(view.getByText('New: 2026.12.22')).toBeVisible()
  emit({ tools: [kept] })

  // A new problem is also told where one is working, once, whoever started the job.
  await job({ problem: { code: 'download', message: 'no route' } })
  await expect(messages.getByText('The download failed')).toBeVisible()
  await expect(view.getByRole('alert')).toHaveCount(0)
  await dismiss()
  // The job of somebody else that ends well is not commented.
  await job()
  await expect(view.getByRole('status').filter({ hasText: 'Working' })).toHaveCount(0)
  await expect(messages).toHaveCount(0)

  // What was started here says how it ended.
  const cookies = status.cookies
  await click('Test cookies')
  await job({ cookies: { ...cookies, youtube: 'accepted' } })
  await expect(messages.getByText('YouTube accepts them.')).toBeVisible()
  await dismiss()
  await click('Test cookies')
  await job({ cookies: { ...cookies, youtube: 'rejected' } })
  await expect(messages.getByText('YouTube rejects them.')).toBeVisible()
  await dismiss()
  await click('Look for new versions')
  await job()
  await expect(messages.getByText('No new versions')).toBeVisible()
  await dismiss()
  await click('Update: yt-dlp')
  await job()
  await expect(messages.getByText('No new versions')).toBeVisible()
  await dismiss()
  await click('Look for new versions')
  await job({ tools: [{ ...kept, update: newer }] })
  await expect(badge).toHaveCount(1)
  await expect(messages).toHaveCount(0)
  await click('Update: yt-dlp')
  await job({ tools: [{ ...kept, active: newer }] })
  await expect(view.getByRole('button', { name: /^Update: yt-dlp/ })).toBeEnabled()
  await expect(messages).toHaveCount(0)

  // YouTube can be asked at any time, and the message says whether it was asked at all.
  emit({ youtube: 'ERROR: page changed', tools: [kept] })
  await expect(view.getByText('YouTube did not answer at the last test')).toBeVisible()
  sent.length = 0
  await click('Test YouTube')
  const memory = 'there is not enough memory: 414 MB have to be free, and there are 300 MB'
  await job({ youtube: null, untested: memory })
  expect(sent).toEqual(['POST /test'])
  await expect(messages.getByText('YouTube could not be tested')).toBeVisible()
  await dismiss()
  await expect(view.getByText('YouTube could not be tested')).toBeVisible()
  await expect(view.getByText('Cookies or another version')).toHaveCount(0)
  await view.getByText('Details').click()
  await expect(view.getByText(memory)).toBeVisible()
  await click('Test YouTube')
  await job({ untested: null })
  await expect(messages.getByText('YouTube works')).toBeVisible()
  // Nothing says whether it was tested, so this is always offered.
  await expect(view.getByRole('button', { name: 'Test YouTube' })).toBeEnabled()
  await dismiss()
  // A version that waits because of this says so, and so does the problem of its update.
  await click('Update: yt-dlp')
  await job({
    tools: [{ ...kept, waiting: newer, untested: memory }],
    problem: { code: 'memory', message: memory },
  })
  await expect(messages.getByText('There is too little memory')).toBeVisible()
  await expect(view.getByText('too little memory to test it with YouTube')).toBeVisible()
  await expect(view.getByText('YouTube did not work with it')).toHaveCount(0)
  await dismiss()
  emit({ tools: [kept], problem: null })

  // After restoring a backup, the database knows nothing of cookies that are still there. They can
  // be deleted, also while the module does not work.
  for (const state of ['ready', 'broken'] as const) {
    emit({ state, cookies: { youtube: 'untested', sites: cookies.sites } })
    await expect(view.getByText('YouTube: with a session')).toBeVisible()
    await expect(view.getByText(/^Saved on/)).toHaveCount(0)
    sent.length = 0
    await click('Delete cookies')
    await expect.poll(() => sent).toEqual(['DELETE /cookies'])
  }
  // The rest needs the tools.
  await expect(view.getByRole('button', { name: 'Save cookies' })).toHaveCount(0)
  await expect(view.getByRole('button', { name: 'Test cookies' })).toHaveCount(0)
  emit({ cookies: { youtube: 'untested', sites: [] } })
  await expect(view.getByRole('heading', { name: 'Cookies' })).toHaveCount(0)
  emit({ state: 'ready', cookies })

  // Twice clicked is once done, whether or not the answer has arrived in between.
  for (delay of [0, 500]) {
    sent.length = 0
    await view.getByRole('button', { name: /^Return to/ }).dblclick()
    await expect(view.getByRole('button', { name: /^Return to/ })).toBeEnabled()
    expect(sent).toEqual(['POST /tools/yt_dlp/rollback'])
  }
  delay = 0

  // The list of channels keeps the focus while a job runs, and changes nothing then.
  const channel = view.getByLabel('Versions of yt-dlp')
  await channel.focus()
  sent.length = 0
  emit({ busy: true })
  await expect(channel).toHaveAttribute('aria-disabled', 'true')
  await expect(channel).toBeFocused()
  await channel.evaluate((select: HTMLSelectElement) => {
    select.value = 'nightly'
    select.dispatchEvent(new Event('change', { bubbles: true }))
  })
  await expect(channel).toHaveValue('stable')
  expect(sent).toEqual([])
  emit({ busy: false })

  // A job that starts while the question is open is explained.
  await click('Remove module')
  emit({ busy: true })
  await view.getByRole('dialog').getByRole('button', { name: 'Remove module' }).click()
  await expect(messages.getByText('Something is still being done')).toBeVisible()
  expect(sent).toEqual([])
  emit({ busy: false })

  // What was typed goes with the module.
  const content = view.getByLabel('Content of cookies.txt')
  await content.fill('typed')
  emit({ state: 'not_installed' })
  await expect(content).toHaveCount(0)
  emit({ state: 'ready' })
  await expect(content).toHaveValue('')
  expect(errors).toEqual([])
  await context.close()
})

test('a recording is split into songs', async () => {
  await go('Music library')
  const recording = {
    name: 'Trio - Evening.wav',
    mimeType: 'audio/wav',
    // Silence at 67 to 70, and at 137 to 140 seconds.
    buffer: wav(300, 205, 70, 8000),
  }
  await page.locator('input[type=file][accept]').setInputFiles(recording)
  await expect(button(/^Evening/)).toBeVisible({ timeout: 20_000 })
  await button('Actions: Evening').click()
  await page.getByRole('menuitem', { name: 'Split into songs' }).click()
  await expect(page.getByRole('heading', { level: 1 })).toHaveText('Evening')
  const parts = page.getByRole('region', { name: 'Parts' }).getByRole('listitem')
  await expect(parts).toHaveCount(3, { timeout: 30_000 })
  const starts = page.getByLabel(/^Begins at/)
  await expect(starts.nth(1)).toHaveValue(/^1:08/)

  // A cut is moved with the keyboard, and with the mouse.
  const cut = page.getByRole('slider', { name: /^Cut 1/ })
  await starts.nth(1).fill('1:08')
  await starts.nth(1).press('Tab')
  await cut.press('Shift+ArrowRight')
  await expect(starts.nth(1)).toHaveValue('1:09')
  const from = (await cut.boundingBox())!
  await page.mouse.move(from.x + from.width / 2, from.y + 40)
  await page.mouse.down()
  await page.mouse.move(from.x + 120, from.y + 40, { steps: 4 })
  await page.mouse.up()
  await expect(starts.nth(1)).not.toHaveValue('1:09')
  // Letting go of it does not start the recording.
  await expect(button('Pause')).toHaveCount(0)
  await starts.nth(1).fill('nonsense')
  await starts.nth(1).press('Tab')
  await expect(starts.nth(1)).not.toHaveValue('nonsense')

  // Joined, cut again, and found in another way, which asks because something would be lost.
  await button(/^Join with the next one/)
    .first()
    .click()
  await expect(parts).toHaveCount(2)
  await button(/^Cut in two/)
    .first()
    .click()
  await expect(parts).toHaveCount(3)
  await expect(page.getByText('Changes are saved')).toBeVisible()
  await page.getByText('Look for the songs in another way').click()
  await page.getByRole('combobox', { name: 'How' }).selectOption('List with times')
  await page.getByLabel(/^Songs/).fill('0:00 Opener\n1:08.5\n1:08 Guest - Middle\n9:00 End')
  await button('Look for songs').click()
  await page.getByRole('dialog').getByRole('button', { name: 'Look for songs' }).click()
  await expect(page.getByText('The time in line 4 is after the end')).toBeVisible()
  // The browser reports the refused request as well.
  expect(problems.splice(0)).toEqual([expect.stringContaining('422')])
  await page.getByLabel(/^Songs/).fill('0:00 Opener\n1:08 Guest - Middle\n2:18 End')
  await button('Look for songs').click()
  await page.getByRole('dialog').getByRole('button', { name: 'Look for songs' }).click()
  await expect(page.getByLabel('Title, 2')).toHaveValue('Middle')
  await expect(page.getByLabel('Artist, 2')).toHaveValue('Guest')
  await button('Swap artist and title').click()
  await expect(page.getByLabel('Title, 2')).toHaveValue('Guest')
  await button('Swap artist and title').click()

  await page.getByLabel('Title, 3').fill('')
  await expect(page.getByText('Changes are saved')).toBeVisible()
  await button('Cut 3 songs').click()
  await expect(page.getByText('A song needs a title')).toBeVisible()
  expect(problems.splice(0)).toEqual([expect.stringContaining('422')])
  await page.getByLabel(/^Keep/).nth(2).uncheck()
  await page.getByRole('textbox', { name: 'Album' }).fill('One Evening')
  // Everything is still there after the page was loaded again.
  await expect(page.getByText('Changes are saved')).toBeVisible()
  await page.reload()
  await expect(page.getByRole('textbox', { name: 'Album' })).toHaveValue('One Evening')
  await expect(page.getByLabel(/^Keep/).nth(2)).not.toBeChecked()
  await expect(page.getByText('02 - Guest - Middle.flac')).toBeVisible()
  // Next to the library, somebody sees that it waits.
  await go('Music library')
  await page.getByRole('link', { name: /^Split 1/ }).click()
  await page.getByRole('link', { name: /^Evening/ }).click()
  await page.getByLabel('Replace the original').check()
  await button('Cut 2 songs').click()
  await page.getByRole('dialog').getByRole('button', { name: 'Cut 2 songs' }).click()
  await expect(page.getByText('The songs are in the library.')).toBeVisible({ timeout: 30_000 })
  await page.getByRole('link', { name: 'Open the folder' }).click()
  await expect(button(/^Opener/)).toBeVisible()
  await expect(button(/^Middle/)).toBeVisible()
  await expect(button(/^Evening/)).toHaveCount(0)
  await expect(page.getByText('Being analyzed')).toHaveCount(0, { timeout: 20_000 })
  // Back to the station, where the next test starts.
  await page.getByRole('link', { name: /^Lobby/ }).click()
})

test('editorial comments are edited in the library, imported with preview and hidden publicly', async () => {
  await go('Music library')
  const { tracks } = await (
    await page.request.get('/api/v1/tracks?folder=&direct=true&sort=title')
  ).json()
  const [first, second] = tracks as components['schemas']['Track'][]
  expect(first && second).toBeTruthy()

  await button(new RegExp(`^${first!.title}`)).dblclick()
  const dialog = page.getByRole('dialog')
  await dialog.getByLabel('Editorial comment').fill('Manual editorial note kept safe.')
  await dialog.getByRole('button', { name: 'Save', exact: true }).click()
  await expect(page.getByText('Saved')).toBeVisible()
  await dialog.getByRole('button', { name: 'Close' }).click()

  await button('Import comments').click()
  const importer = page.getByRole('dialog', { name: 'Import comments' })
  const csv = [
    '\uFEFFCódigo,ID de lista,Lista,ID pista,Artista,Título,Comentario',
    `A,121,Evening,${first!.id},"${first!.artist}","${first!.title}",Attempted replacement.`,
    `A,121,Evening,${second!.id},"${second!.artist}","${second!.title}",Imported justification for ${second!.title}.`,
  ].join('\n')
  await importer.locator('input[type=file]').setInputFiles({
    name: 'editorial-comments.csv',
    mimeType: 'text/csv',
    buffer: Buffer.from(csv, 'utf8'),
  })
  await expect(
    importer.getByText('2 rows · 1 to save · 1 protected · 0 unchanged · 0 with problems'),
  ).toBeVisible()
  await expect(importer.getByText('Current: Manual editorial note kept safe.')).toBeVisible()
  await importer.getByRole('button', { name: 'Import (1)' }).click()
  await expect(importer).toHaveCount(0)

  await button(new RegExp(`^${first!.title}`)).dblclick()
  await expect(dialog.getByLabel('Editorial comment')).toHaveValue(
    'Manual editorial note kept safe.',
  )
  await dialog.getByRole('button', { name: 'Close' }).click()

  await button(new RegExp(`^${second!.title}`)).dblclick()
  await expect(dialog.getByLabel('Editorial comment')).toHaveValue(
    `Imported justification for ${second!.title}.`,
  )
  await dialog.getByRole('button', { name: 'Close' }).click()

  // Public player never displays editorial comments.
  const publicStation = await (await page.request.get('/api/v1/public/lobby')).text()
  expect(publicStation).not.toContain('Manual editorial note kept safe.')
  expect(publicStation).not.toContain(`Imported justification for ${second!.title}.`)

  await page.getByRole('link', { name: /^Lobby/ }).click()
})

test('all pages open, in both languages', async () => {
  for (const name of ['History', 'Listeners', 'Settings', 'Administration']) {
    await go(name)
    await expect(page.getByRole('heading', { level: 1 })).toHaveText(name)
  }
  const sections = [
    'Users',
    'Server',
    'Modules',
    'API keys',
    'Webhooks',
    'Backups',
    'Migration',
    'Log',
    'System',
  ]
  for (const name of sections) {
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
