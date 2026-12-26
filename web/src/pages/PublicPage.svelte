<script lang="ts">
  import {
    ArrowDown,
    ArrowUp,
    ExternalLink,
    ImageUp,
    Monitor,
    Plus,
    Smartphone,
    Trash2,
  } from '@lucide/svelte'
  import { api, ok, send, type S } from '../lib/api'
  import { t, type Key } from '../lib/i18n.svelte'
  import { live } from '../lib/live.svelte'
  import { BLOCKS, type Block, type Design } from '../lib/page'
  import { attempt } from '../lib/toast.svelte'
  import { ask } from '../ui/ask.svelte'
  import Check from '../ui/Check.svelte'
  import Copy from '../ui/Copy.svelte'
  import Field from '../ui/Field.svelte'
  import Range from '../ui/Range.svelte'
  import SaveBar from '../ui/SaveBar.svelte'

  let { id }: { id: number } = $props()
  const params = $derived({ path: { station: id } })
  const station = $derived(live.stations.get(id)!)

  let design = $state<Design | null>(null)
  let saved = $state('')
  let images = $state.raw<{ background?: string | null; logo?: string | null }>({})
  let phone = $state(false)
  let frame = $state<HTMLIFrameElement>()
  const changed = $derived(design !== null && JSON.stringify(design) !== saved)
  const parts = $derived([
    ...(design?.blocks ?? []),
    ...BLOCKS.filter((b) => !design?.blocks.includes(b)),
  ])

  function take(page: S['StationPage']) {
    images = page
    design = page.design as Design
    saved = JSON.stringify(page.design)
  }
  $effect(() => {
    attempt(async () => take(await ok(api.GET('/api/v1/stations/{station}/page', { params }))))
  })
  async function save(e: SubmitEvent) {
    e.preventDefault()
    const body = $state.snapshot(design)!
    await attempt(async () => {
      take(await ok(api.PUT('/api/v1/stations/{station}/page', { params, body })))
    }, t('saved'))
  }
  async function reset() {
    if (!(await ask(t('page.reset_ask'), t('page.reset')))) return
    const js = JSON.parse(saved).js
    design = {
      theme: 'auto',
      accent: '',
      background: { type: 'music' },
      layout: 'column',
      position: 'center',
      middle: false,
      card: false,
      cover_shape: 'rounded',
      cover_size: 'large',
      show_name: true,
      show_description: true,
      show_languages: true,
      show_volume: true,
      blocks: BLOCKS.filter((b) => b !== 'text' && b !== 'links'),
      text: '',
      links: [],
      css: '',
      js: live.can('admin') ? '' : js,
    }
  }

  // The page itself in a frame, which gets every change before it is saved.
  const absolute = (url: string) => (url.startsWith('/') ? location.origin + url : url)
  const preview = $derived.by(() => {
    if (!station.page) return ''
    const url = new URL(station.page, location.origin)
    url.searchParams.set('preview', '')
    return url.pathname + url.search
  })
  function show() {
    if (!design) return
    const page = { ...images, design: $state.snapshot(design), script: null }
    frame?.contentWindow?.postMessage({ type: 'rustycast-design', page }, location.origin)
  }
  $effect(show)
  $effect(() => {
    const receive = (e: MessageEvent) => {
      if (e.source === frame?.contentWindow && e.data?.type === 'rustycast-ready') show()
    }
    addEventListener('message', receive)
    return () => removeEventListener('message', receive)
  })

  const KINDS: Record<Design['background']['type'], () => Design['background']> = {
    music: () => ({ type: 'music' }),
    color: () => ({ type: 'color', color: '#16181d' }),
    gradient: () => ({ type: 'gradient', from: '#1d2b53', to: '#7e2553', angle: 160 }),
    image: () => ({ type: 'image', dim: 55, blur: 0 }),
  }
  function toggle(block: Block) {
    const at = design!.blocks.indexOf(block)
    if (at < 0) design!.blocks.push(block)
    else design!.blocks.splice(at, 1)
  }
  function move(block: Block, by: -1 | 1) {
    const at = design!.blocks.indexOf(block)
    design!.blocks.splice(at, 1)
    design!.blocks.splice(at + by, 0, block)
  }

  const upload = (kind: 'background' | 'logo', file?: File) =>
    file &&
    attempt(async () => {
      images = await send<S['StationPage']>('PUT', `/api/v1/stations/${id}/page/${kind}`, file)
    }, t('saved'))
  const removeImage = (image: 'background' | 'logo') =>
    attempt(async () => {
      const path = { station: id, image }
      images = await ok(api.DELETE('/api/v1/stations/{station}/page/{image}', { params: { path } }))
    })

  const embed = $derived(
    station.page &&
      `<iframe src="${absolute(station.page)}" title="${station.name.replace(/["<>&]/g, '')}" ` +
        `width="100%" height="640" style="border:0" allow="autoplay"></iframe>`,
  )
  const CLASSES =
    '.rc-page, .rc-background, .rc-content, .rc-now, .rc-title, .rc-artist, .rc-play, .rc-volume, ' +
    BLOCKS.map((b) => `.rc-${b}`).join(', ')
</script>

{#snippet choice(
  label: string,
  key: 'theme' | 'layout' | 'position' | 'cover_shape' | 'cover_size',
  options: [string, Key][],
)}
  <Field {label}>
    <select class="input" bind:value={design![key]}>
      {#each options as [value, text] (value)}<option {value}>{t(text)}</option>{/each}
    </select>
  </Field>
{/snippet}

{#snippet picture(kind: 'background' | 'logo')}
  <div class="flex flex-wrap items-center gap-2">
    {#if images[kind]}
      <img src={images[kind]} alt="" class="h-14 max-w-32 rounded-md bg-raised object-contain" />
    {/if}
    <label class="btn cursor-pointer">
      <ImageUp size={18} />{t('page.upload')}
      <input
        type="file"
        class="sr-only"
        accept="image/jpeg,image/png,image/webp"
        aria-label="{t(kind === 'logo' ? 'page.logo' : 'page.background')}: {t('page.upload')}"
        onchange={(e) => {
          upload(kind, e.currentTarget.files?.[0])
          e.currentTarget.value = ''
        }}
      />
    </label>
    {#if images[kind]}
      <button
        type="button"
        class="icon-btn"
        aria-label="{t('remove')}: {t(kind === 'logo' ? 'page.logo' : 'page.background')}"
        onclick={() => removeImage(kind)}
      >
        <Trash2 size={18} />
      </button>
    {/if}
  </div>
  <p class="hint">{t('page.upload_hint')}</p>
{/snippet}

<header class="flex flex-wrap items-center gap-3">
  <h1 class="grow">{t('nav.page')}</h1>
  {#if station.page}
    <a class="btn" href={station.page} target="_blank">
      <ExternalLink size={18} />{t('page.open')}
    </a>
  {/if}
</header>
{#if !station.page}
  <p class="panel p-4" role="status">
    {t('page.off')} <a class="underline" href="/s/{id}/settings">{t('page.off_link')}</a>
  </p>
{/if}

{#if design}
  {const d = $derived(design)}
  {const b = $derived(design.background)}
  <div
    class="grid items-start gap-5 {station.page
      ? 'xl:grid-cols-[minmax(0,1fr)_minmax(0,1.1fr)]'
      : ''}"
  >
    <form class="grid gap-5 max-xl:order-2" onsubmit={save}>
      <p class="hint">{t('page.intro')}</p>

      <section class="panel grid gap-4 p-4 sm:grid-cols-2">
        <h2 class="sm:col-span-2">{t('page.look')}</h2>
        {@render choice(t('theme'), 'theme', [
          ['auto', 'page.theme.auto'],
          ['light', 'page.theme.light'],
          ['dark', 'page.theme.dark'],
        ])}
        <div class="grid content-start gap-1">
          <label class="label" for="accent">{t('page.accent')}</label>
          <div class="flex items-center gap-2">
            <input
              id="accent"
              type="color"
              class="input h-9 w-16! p-1!"
              value={d.accent || '#e8623a'}
              oninput={(e) => (d.accent = e.currentTarget.value)}
            />
            {#if d.accent}
              <button type="button" class="btn" onclick={() => (d.accent = '')}>
                {t('page.accent_default')}
              </button>
            {/if}
          </div>
        </div>
        <Field label={t('page.background')} class="sm:col-span-2">
          <select
            class="input"
            value={b.type}
            onchange={(e) =>
              (d.background = KINDS[e.currentTarget.value as Design['background']['type']]())}
          >
            {#each ['music', 'color', 'gradient', 'image'] as const as kind (kind)}
              <option value={kind}>{t(`page.background.${kind}`)}</option>
            {/each}
          </select>
        </Field>
        {#if b.type === 'color'}
          <Field label={t('color')}>
            <input type="color" class="input h-9 w-16! p-1!" bind:value={b.color} />
          </Field>
        {:else if b.type === 'gradient'}
          <div class="flex gap-4">
            <Field label={t('page.color_from')}>
              <input type="color" class="input h-9 w-16! p-1!" bind:value={b.from} />
            </Field>
            <Field label={t('page.color_to')}>
              <input type="color" class="input h-9 w-16! p-1!" bind:value={b.to} />
            </Field>
          </div>
          <Field label="{t('page.angle')}: {b.angle}°">
            <Range min={0} max={360} step={5} bind:value={b.angle} />
          </Field>
        {:else if b.type === 'image'}
          <div class="grid gap-2 sm:col-span-2">{@render picture('background')}</div>
          <Field label="{t('page.dim')}: {b.dim} %">
            <Range min={0} max={100} step={5} bind:value={b.dim} />
          </Field>
          <Field label="{t('page.blur')}: {b.blur} px">
            <Range min={0} max={60} step={1} bind:value={b.blur} />
          </Field>
        {/if}
      </section>

      <section class="panel grid gap-4 p-4 sm:grid-cols-2">
        <h2 class="sm:col-span-2">{t('page.arrangement')}</h2>
        {@render choice(t('page.arrangement'), 'layout', [
          ['column', 'page.layout.column'],
          ['split', 'page.layout.split'],
        ])}
        {@render choice(t('page.position'), 'position', [
          ['left', 'page.position.left'],
          ['center', 'page.position.center'],
          ['right', 'page.position.right'],
        ])}
        {@render choice(t('page.cover_shape'), 'cover_shape', [
          ['square', 'page.shape.square'],
          ['rounded', 'page.shape.rounded'],
          ['circle', 'page.shape.circle'],
        ])}
        {@render choice(t('page.cover_size'), 'cover_size', [
          ['small', 'page.size.small'],
          ['medium', 'page.size.medium'],
          ['large', 'page.size.large'],
        ])}
        <Check label={t('page.middle')} bind:checked={d.middle} />
        <Check label={t('page.card')} bind:checked={d.card} />
      </section>

      <section class="panel grid gap-3 p-4">
        <h2>{t('page.parts')}</h2>
        <p class="hint">{t('page.parts_hint')}</p>
        <ul>
          {#each parts as block (block)}
            {const at = $derived(d.blocks.indexOf(block))}
            <li class="grid gap-3 border-t border-line py-1.5">
              <div class="flex items-center gap-1">
                <div class="grow">
                  <Check
                    label={t(`page.block.${block}`)}
                    hint={block === 'requests' ? t('page.block.requests_hint') : undefined}
                    bind:checked={() => at >= 0, () => toggle(block)}
                  />
                </div>
                {#if at >= 0}
                  <button
                    type="button"
                    class="icon-btn"
                    disabled={at === 0}
                    aria-label="{t('up')}: {t(`page.block.${block}`)}"
                    onclick={() => move(block, -1)}
                  >
                    <ArrowUp size={18} />
                  </button>
                  <button
                    type="button"
                    class="icon-btn"
                    disabled={at === d.blocks.length - 1}
                    aria-label="{t('down')}: {t(`page.block.${block}`)}"
                    onclick={() => move(block, 1)}
                  >
                    <ArrowDown size={18} />
                  </button>
                {/if}
              </div>
              {#if at >= 0 && block === 'header'}
                <div class="grid gap-x-4 pb-2 pl-13 sm:grid-cols-2">
                  <Check label={t('page.show_name')} bind:checked={d.show_name} />
                  <Check label={t('page.show_description')} bind:checked={d.show_description} />
                  <Check label={t('page.show_languages')} bind:checked={d.show_languages} />
                  <div class="mt-2 grid gap-2 sm:col-span-2">
                    <span class="label">{t('page.logo')}</span>
                    {@render picture('logo')}
                  </div>
                </div>
              {:else if at >= 0 && block === 'player'}
                <div class="pb-2 pl-13">
                  <Check label={t('page.show_volume')} bind:checked={d.show_volume} />
                </div>
              {:else if at >= 0 && block === 'text'}
                <textarea
                  class="input mb-2"
                  maxlength="5000"
                  bind:value={d.text}
                  aria-label={t('page.block.text')}></textarea>
              {:else if at >= 0 && block === 'links'}
                <div class="grid gap-2 pb-2">
                  {#each d.links as link, i (i)}
                    <div class="flex gap-2">
                      <input
                        class="input basis-2/5"
                        required
                        maxlength="60"
                        placeholder={t('page.link_name')}
                        aria-label={t('page.link_name')}
                        bind:value={link.label}
                      />
                      <input
                        class="input"
                        required
                        maxlength="2000"
                        pattern="(https?://|mailto:|tel:).+"
                        placeholder="https://"
                        aria-label={t('page.link_url')}
                        bind:value={link.url}
                      />
                      <button
                        type="button"
                        class="icon-btn"
                        aria-label="{t('remove')}: {link.label}"
                        onclick={() => d.links.splice(i, 1)}
                      >
                        <Trash2 size={18} />
                      </button>
                    </div>
                  {/each}
                  <button
                    type="button"
                    class="btn justify-self-start"
                    disabled={d.links.length >= 20}
                    onclick={() => d.links.push({ label: '', url: '' })}
                  >
                    <Plus size={18} />{t('page.link_add')}
                  </button>
                </div>
              {/if}
            </li>
          {/each}
        </ul>
      </section>

      <section class="panel grid gap-4 p-4">
        <h2>{t('page.code')}</h2>
        <Field label="CSS" hint={t('page.css_hint', { classes: CLASSES })}>
          <textarea
            class="input min-h-40! font-mono"
            spellcheck="false"
            autocapitalize="off"
            placeholder={'.rc-title {\n  text-transform: uppercase;\n}'}
            bind:value={d.css}></textarea>
        </Field>
        <Field
          label="JavaScript"
          hint="{live.can('admin') ? '' : t('page.js_admin')} {t('page.js_hint')}"
        >
          <textarea
            class="input min-h-40! font-mono"
            spellcheck="false"
            autocapitalize="off"
            readonly={!live.can('admin')}
            placeholder={"document.addEventListener('rustycast', (e) => {\n  console.log(e.detail.now?.title)\n})"}
            bind:value={d.js}></textarea>
        </Field>
      </section>

      {#if embed}
        <section class="panel grid gap-2 p-4">
          <h2>{t('page.embed')}</h2>
          <Copy value={embed} label={t('page.embed')} />
        </section>
      {/if}
      <button type="button" class="btn justify-self-start" onclick={reset}>
        {t('page.reset')}
      </button>
      <SaveBar {changed} ondiscard={() => (design = JSON.parse(saved))} />
    </form>

    {#if preview}
      <section class="grid gap-3 xl:sticky xl:top-5" aria-label={t('page.preview')}>
        <div class="flex items-center justify-between gap-3">
          <h2>{t('page.preview')}</h2>
          <div class="segments">
            <button
              type="button"
              aria-pressed={!phone}
              aria-label={t('page.desktop')}
              title={t('page.desktop')}
              onclick={() => (phone = false)}
            >
              <Monitor size={18} />
            </button>
            <button
              type="button"
              aria-pressed={phone}
              aria-label={t('page.mobile')}
              title={t('page.mobile')}
              onclick={() => (phone = true)}
            >
              <Smartphone size={18} />
            </button>
          </div>
        </div>
        <!-- Shown at half size, so that a computer screen fits. -->
        <div
          class={[
            'overflow-hidden rounded-xl border border-line shadow-lift',
            phone ? 'mx-auto h-[640px] w-[360px] max-w-full' : 'h-[min(70vh,640px)] w-full',
          ]}
        >
          <iframe
            bind:this={frame}
            src={preview}
            title={t('page.preview')}
            class={['border-0', phone ? 'size-full' : 'size-[200%] origin-top-left scale-50']}
          ></iframe>
        </div>
      </section>
    {/if}
  </div>
{/if}
