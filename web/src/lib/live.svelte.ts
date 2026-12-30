import { SvelteMap } from 'svelte/reactivity'
import { api, ok, whenLoggedOut, type S } from './api'

const ROLES: S['Role'][] = ['viewer', 'operator', 'manager', 'admin']

/** Everything that the server tells us without being asked. */
class Live {
  status = $state<S['ServerStatus'] | null>(null)
  unreachable = $state(false)
  connected = $state(false)
  stations = new SvelteMap<number, S['StationStatus']>()
  /** When the status of a station arrived, to know the current position. */
  #received = new Map<number, number>()
  alerts = $state.raw<S['Alert'][]>([])
  library = $state.raw<S['LibraryStats'] | null>(null)
  /** How far the analysis of songs is. */
  analysis = $state.raw<S['AnalysisProgress'] | null>(null)
  /**
   * The download module, for administrators. The administration asks for it, and the server sends
   * them every change, whether or not somebody has asked.
   */
  module = $state.raw<S['ModuleStatus'] | null>(null)
  /** Counts up with every connection, to read again what the greeting does not tell. */
  connections = $state(0)
  /** Counts what makes an answer about the module out of date. */
  #moduleNews = 0
  /** The administrator that the module was read for. */
  #administrator = ''
  meters = $state.raw<S['Meters'] | null>(null)
  spectrum = $state.raw<S['Spectrum'] | null>(null)
  /** Counts up when something has to be loaded again. */
  queues = new SvelteMap<number, number>()
  requests = new SvelteMap<number, number>()
  playlists = new SvelteMap<number, number>()
  presetsVersion = $state(0)
  /** The first also counts what has begun or ended, the second only how far downloads are. */
  downloadsVersion = $state(0)
  downloadsProgress = $state(0)
  /** How many downloads wait until somebody says which song it is. */
  choices = $state(0)
  /** Counts up when something about a recording that is split has changed. */
  splitsVersion = $state(0)
  /** How many of them wait for somebody. */
  splitsWaiting = $state(0)
  libraryVersion = $state(0)
  /** Milliseconds, updated four times per second. */
  now = $state(Date.now())
  metered = $state<number | null>(null)
  #analyze = false

  #socket: WebSocket | null = null
  #retry = 0

  constructor() {
    setInterval(() => (this.now = Date.now()), 250)
    whenLoggedOut(() => this.refresh())
  }

  get account() {
    return this.status?.account ?? null
  }

  can(role: S['Role']): boolean {
    return !!this.account && ROLES.indexOf(this.account.role) >= ROLES.indexOf(role)
  }

  /** Takes over the state of the module that a request answers with. */
  async takeModule(request: () => Promise<S['ModuleStatus']>) {
    if (!this.can('admin')) return
    const before = this.#moduleNews
    const module = await request()
    // An event that arrived in the meantime can be newer. One follows every change.
    if (before === this.#moduleNews) this.module = module
  }

  get list(): S['StationStatus'][] {
    return [...this.stations.values()].sort((a, b) => a.name.localeCompare(b.name))
  }

  /** Asks who we are, and connects if somebody is logged in. */
  async refresh() {
    try {
      this.status = await ok(api.GET('/api/v1/status'))
      this.unreachable = false
    } catch {
      this.unreachable = true
      setTimeout(() => this.refresh(), 3000)
      return
    }
    const administrator = this.can('admin') ? this.account!.name : ''
    if (administrator !== this.#administrator) {
      this.#administrator = administrator
      this.#moduleNews++
      this.module = null
    }
    if (this.account) {
      this.library = await ok(api.GET('/api/v1/library')).catch(() => null)
      this.analysis = await ok(api.GET('/api/v1/library/analysis')).catch(() => null)
      this.connect()
    } else {
      this.#socket?.close()
      this.#socket = null
      this.stations.clear()
    }
  }

  connect() {
    if (this.#socket) {
      this.#socket.onclose = null
      this.#socket.close()
    }
    const spectrum = this.#analyze ? `&spectrum=${this.metered}` : ''
    const query = this.metered ? `?meters=${this.metered}${spectrum}` : ''
    const base = location.origin.replace(/^http/, 'ws')
    const socket = new WebSocket(`${base}/api/v1/events${query}`)
    this.#socket = socket
    socket.onopen = () => (this.#retry = 0)
    socket.onmessage = (m) => this.#handle(JSON.parse(m.data) as S['Event'])
    socket.onclose = () => {
      this.connected = false
      this.meters = this.spectrum = null
      this.#retry = Math.min(this.#retry + 1, 6)
      // The status also reveals whether the session has ended.
      setTimeout(() => this.refresh(), 500 * this.#retry)
    }
  }

  /** Receive level meters and the spectrum of a station while a page shows them. */
  meter(station: number | null, analyze = false) {
    if (this.metered === station && this.#analyze === analyze) return
    this.#analyze = analyze
    this.metered = station
    this.meters = this.spectrum = null
    if (this.#socket) this.connect()
  }

  /** Seconds from the beginning of the current track. */
  position(id: number): number {
    const s = this.stations.get(id)
    if (!s?.now) return 0
    const moved =
      s.state === 'playing' ? (this.now - (this.#received.get(id) ?? this.now)) / 1000 : 0
    return Math.min(s.now.position + Math.max(0, moved), s.now.duration ?? Infinity)
  }

  update(station: S['StationStatus']) {
    this.#received.set(station.id, Date.now())
    this.stations.set(station.id, station)
  }

  #handle(e: S['Event']) {
    const count = (map: SvelteMap<number, number>, id: number) =>
      map.set(id, (map.get(id) ?? 0) + 1)
    switch (e.type) {
      case 'hello': {
        this.connected = true
        this.connections++
        const ids = new Set(e.stations.map((s) => s.id))
        for (const id of this.stations.keys()) if (!ids.has(id)) this.stations.delete(id)
        for (const s of e.stations) {
          this.update(s)
          count(this.queues, s.id)
          count(this.requests, s.id)
          count(this.playlists, s.id)
        }
        this.alerts = e.alerts
        this.libraryVersion++
        this.presetsVersion++
        if (this.status) this.status.name = e.name
        break
      }
      case 'station':
        this.update(e.station)
        break
      case 'station_removed':
        this.stations.delete(e.station)
        break
      case 'queue':
        count(this.queues, e.station)
        break
      case 'playlists':
        count(this.playlists, e.station)
        break
      case 'presets':
        this.presetsVersion++
        break
      case 'server':
        if (this.status) this.status.name = e.name
        break
      case 'requests':
        count(this.requests, e.station)
        break
      case 'library':
        this.library = e.stats
        this.libraryVersion++
        break
      case 'analysis':
        this.analysis = e.progress
        break
      case 'alerts':
        this.alerts = e.alerts
        break
      case 'module':
        this.#moduleNews++
        this.module = e.module
        break
      case 'downloads':
        if (this.status) this.status.downloads = e.ready
        if (e.list) this.downloadsVersion++
        else this.downloadsProgress++
        break
      case 'splits':
        this.splitsVersion++
        break
      case 'meters':
        if (e.station === this.metered) this.meters = e.meters
        break
      case 'spectrum':
        if (e.station === this.metered) this.spectrum = e.spectrum
        break
    }
  }
}

export const live = new Live()

/** A newer version of a tool that is worth telling about: the one that already waits is not. */
export function newVersion(tool: S['ToolStatus']): S['Version'] | null {
  return tool.update && tool.update.name !== tool.waiting?.name ? tool.update : null
}
