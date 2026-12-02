import { describe, expect, it } from 'vitest';
import { formatElapsed, formatRemaining, formatTime, gridColumns } from './format';

describe('format', () => {
  it('time_formats', () => {
    expect(formatTime(0)).toBe('0:00');
    expect(formatTime(65)).toBe('1:05');
    expect(formatTime(65.9)).toBe('1:05');
    expect(formatTime(3600)).toBe('60:00');
    expect(formatTime(-3)).toBe('0:00');
  });

  it('elapsed_is_h_mm_ss', () => {
    expect(formatElapsed(0)).toBe('0:00:00');
    expect(formatElapsed(3725.9)).toBe('1:02:05');
    expect(formatElapsed(-4)).toBe('0:00:00');
  });

  it('remaining_rounds', () => {
    expect(formatRemaining(0)).toBe('00:00');
    expect(formatRemaining(134.4)).toBe('02:14');
    expect(formatRemaining(134.6)).toBe('02:15');
    expect(formatRemaining(59.6)).toBe('01:00');
    expect(formatRemaining(-1)).toBe('00:00');
  });

  it('grid_columns_clamps_between_2_and_preferred', () => {
    expect(gridColumns(100, 5)).toBe(2);
    expect(gridColumns(185, 5)).toBe(2); // floor(195/186) = 1, clamped up
    expect(gridColumns(362, 5)).toBe(2); // floor(372/186)
    expect(gridColumns(548, 5)).toBe(3); // floor(558/186)
    expect(gridColumns(919, 5)).toBe(4); // floor(929/186)
    expect(gridColumns(920, 5)).toBe(5); // floor(930/186)
    expect(gridColumns(5000, 5)).toBe(5);
    expect(gridColumns(5000, 10)).toBe(10);
  });
});
