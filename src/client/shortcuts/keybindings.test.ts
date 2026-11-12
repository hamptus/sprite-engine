import { describe, expect, it } from 'vitest';
import { COMMAND_REGISTRY, filterCommands, matchShortcut } from './keybindings';

describe('SpriteStudio Shortcuts & Command Palette', () => {
  it('maps core Aseprite muscle-memory keys cleanly', () => {
    expect(
      matchShortcut({
        key: 'b',
        ctrlKey: false,
        metaKey: false,
        shiftKey: false,
        altKey: false,
      })
    ).toBe('tool.pencil');

    expect(
      matchShortcut({
        key: 'O',
        ctrlKey: false,
        metaKey: false,
        shiftKey: true,
        altKey: false,
      })
    ).toBe('fx.outline');

    expect(
      matchShortcut({
        key: 'z',
        ctrlKey: false,
        metaKey: true,
        shiftKey: false,
        altKey: false,
      })
    ).toBe('edit.undo');
  });

  it('filters Command Palette entries by title, category, or keywords', () => {
    expect(COMMAND_REGISTRY.length).toBeGreaterThan(25);
    const hits = filterCommands('aseprite');
    expect(hits.some((cmd) => cmd.id === 'file.exportAseprite')).toBe(true);
  });
});
