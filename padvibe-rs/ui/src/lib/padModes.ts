import { writable } from 'svelte/store';
import { paletteEntries } from './theme';

/** Paint mode (bank bar toggle): while on, clicking a pad gives it `paintColor` instead of playing it. */
export const paintMode = writable(false);
/** ARGB, or null for the default colour. */
export const paintColor = writable<number | null>(paletteEntries[0].argb);
/** The pad index a dragged tile is over (drag a tile onto another to move / swap / copy it). */
export const dragTarget = writable<number | null>(null);
