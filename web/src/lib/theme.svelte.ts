export type Theme = 'light' | 'dark' | 'auto'

const dark = matchMedia('(prefers-color-scheme: dark)')

class ThemeState {
  choice = $state<Theme>((localStorage.getItem('theme') as Theme) ?? 'auto')

  /** What a page demands, whatever the visitor chose elsewhere. */
  forced: Theme = 'auto'

  apply = () => {
    const choice = this.forced === 'auto' ? this.choice : this.forced
    const isDark = choice === 'dark' || (choice === 'auto' && dark.matches)
    document.documentElement.dataset.theme = isDark ? 'dark' : 'light'
  }

  force(theme: Theme) {
    this.forced = theme
    this.apply()
  }

  set(choice: Theme) {
    this.choice = choice
    localStorage.setItem('theme', choice)
    this.apply()
  }
}

export const theme = new ThemeState()
theme.apply()
dark.addEventListener('change', theme.apply)
