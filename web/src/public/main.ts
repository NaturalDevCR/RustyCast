import { mount } from 'svelte'
import '../app.css'
import '../lib/theme.svelte'
import Player from './Player.svelte'

mount(Player, { target: document.getElementById('app')! })
