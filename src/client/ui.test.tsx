import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { render } from 'hono/jsx/dom';
import { ToolRail } from './components/ToolRail';
import { TopMenuBar } from './components/TopMenuBar';
import { TimelineDock } from './components/TimelineDock';
import { NewSpriteModal } from './components/modals/NewSpriteModal';
import { CommandPaletteModal } from './components/modals/CommandPaletteModal';
import { ensureWasmInitialized, SpriteTabSession } from './wasm/engineClient';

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

  it('renders TopMenuBar dirty indicator and TimelineDock collapsible group hierarchy', async () => {
    const wasmBytes = readFileSync(
      resolve(process.cwd(), 'src/client/wasm/pkg/sprite_wasm_bg.wasm')
    );
    await ensureWasmInitialized(wasmBytes);
    const session = SpriteTabSession.createNew('doc-ui', 'GroupTest', 16, 16, 'rgba');

    const groupId = session.addGroupLayer('Characters');
    session.setActiveLayer(groupId);

    const container = document.createElement('div');
    document.body.appendChild(container);

    const rerenderDock = () => {
      render(
        <div>
          <TopMenuBar
            tabs={[{ id: session.id, name: session.state.name, width: 16, height: 16, dirty: true }]}
            activeTabId={session.id}
            colorMode="rgba"
            isOnline={true}
            swReady={true}
            zenMode={false}
            canUndo={true}
            canRedo={false}
            hasSelection={false}
            onSelectTab={() => {}}
            onCloseTab={() => {}}
            onRenameTab={() => {}}
            onCommand={() => {}}
            onSetColorMode={() => {}}
          />
          <TimelineDock
            session={session}
            revision={session.revision}
            isPlaying={false}
            onTogglePlay={() => {}}
          />
        </div>,
        container
      );
    };

    rerenderDock();
    await flushHonoDom();

    expect(container.querySelector('[aria-label="Unsaved changes"]')).not.toBeNull();

    // Clicking "+ Layer" while a Group is active creates a child layer inside that group
    const addLayerBtn = container.querySelector('[data-testid="add-layer-btn"]') as HTMLButtonElement;
    addLayerBtn.click();
    rerenderDock();
    await flushHonoDom();

    const childLayer = session.state.layers.find((l) => l.parentId === groupId);
    expect(childLayer).toBeDefined();
    expect(container.querySelector(`[data-testid="layer-row-${childLayer!.id}"]`)).not.toBeNull();

    // Collapsing the group hides its child layer row and cel row
    session.setLayerProps(groupId, { collapsed: true });
    rerenderDock();
    await flushHonoDom();
    expect(container.querySelector(`[data-testid="layer-row-${childLayer!.id}"]`)).toBeNull();

    session.dispose();
  });
});
