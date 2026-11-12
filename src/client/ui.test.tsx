import { afterEach, describe, expect, it, vi } from 'vitest';
import { render } from 'hono/jsx/dom';
import { ToolRail } from './components/ToolRail';
import { NewSpriteModal } from './components/modals/NewSpriteModal';
import { CommandPaletteModal } from './components/modals/CommandPaletteModal';

async function flushHonoDom(): Promise<void> {
  await new Promise((resolve) => setTimeout(resolve, 25));
}

describe('Hono JSX DOM UI components', () => {
  afterEach(() => {
    document.body.innerHTML = '';
  });

  it('renders ToolRail with hono/jsx/dom and dispatches tool & swap events', () => {
    const onSelectTool = vi.fn();
    const onSwapColors = vi.fn();
    const container = document.createElement('div');
    document.body.appendChild(container);

    render(
      <ToolRail
        activeTool="pencil"
        primaryColor="#BE4A2FFF"
        secondaryColor="#181425FF"
        onSelectTool={onSelectTool}
        onSwapColors={onSwapColors}
      />,
      container
    );

    const bucketBtn = container.querySelector('[data-testid="tool-bucket"]') as HTMLButtonElement;
    expect(bucketBtn).not.toBeNull();
    bucketBtn.click();
    expect(onSelectTool).toHaveBeenCalledWith('bucket');

    const swapBtn = container.querySelector('[data-testid="rail-swap-colors"]') as HTMLButtonElement;
    swapBtn.click();
    expect(onSwapColors).toHaveBeenCalledTimes(1);
  });

  it('renders NewSpriteModal and submits validated inputs via hono/jsx/dom', async () => {
    const onClose = vi.fn();
    const onCreate = vi.fn();
    const container = document.createElement('div');
    document.body.appendChild(container);

    render(<NewSpriteModal onClose={onClose} onCreate={onCreate} />, container);

    const nameInput = container.querySelector('[data-testid="new-sprite-name"]') as HTMLInputElement;
    nameInput.value = 'Hero Knight';
    nameInput.dispatchEvent(new Event('input', { bubbles: true }));

    const widthInput = container.querySelector(
      '[data-testid="new-sprite-width"]'
    ) as HTMLInputElement;
    widthInput.value = '48';
    widthInput.dispatchEvent(new Event('input', { bubbles: true }));

    await flushHonoDom();

    const confirmBtn = container.querySelector(
      '[data-testid="confirm-new-sprite"]'
    ) as HTMLButtonElement;
    confirmBtn.click();

    expect(onCreate).toHaveBeenCalledWith('Hero Knight', 48, 32, 'rgba', 'endesga-32');
  });

  it('renders CommandPaletteModal, filters commands, and executes on Enter', async () => {
    const onExecute = vi.fn();
    const onClose = vi.fn();
    const container = document.createElement('div');
    document.body.appendChild(container);

    render(<CommandPaletteModal onExecute={onExecute} onClose={onClose} />, container);

    const input = container.querySelector('input[type="text"]') as HTMLInputElement;
    expect(input).not.toBeNull();
    input.value = 'Zen Mode';
    input.dispatchEvent(new Event('input', { bubbles: true }));

    await flushHonoDom();

    input.dispatchEvent(
      new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true })
    );

    expect(onExecute).toHaveBeenCalledWith('view.zenMode');
    expect(onClose).toHaveBeenCalledTimes(1);
  });
});
