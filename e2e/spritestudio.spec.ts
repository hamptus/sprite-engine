import { expect, test } from '@playwright/test';
import { readFileSync } from 'node:fs';

test.describe('SpriteStudio — Rust + WASM Offline Pixel Art & Animation IDE', () => {
  test('boots on Hono Worker, draws with symmetry & FX, exports .aseprite/GIF/Sheet, and reloads 100% offline', async ({
    page,
    context,
    request,
  }) => {
    const pageErrors: string[] = [];
    page.on('pageerror', (err) => pageErrors.push(err.message));

    // 1. Verify Hono Cloudflare Worker health endpoint & security headers
    const healthRes = await request.get('/api/health');
    expect(healthRes.status()).toBe(200);
    expect(healthRes.headers()['x-content-type-options']).toBe('nosniff');
    const healthJson = (await healthRes.json()) as {
      status: string;
      engine: string;
      offlineCapable: boolean;
    };
    expect(healthJson.status).toBe('ok');
    expect(healthJson.engine).toBe('rust-wasm');
    expect(healthJson.offlineCapable).toBe(true);

    // 2. Boot SpriteStudio & wait for WASM + Service Worker precache
    await page.goto('/');
    const appRoot = page.getByTestId('spritestudio-app');
    await expect(appRoot).toBeVisible();
    await expect(page.getByTestId('canvas-dimensions-readout')).toHaveText('32×32');

    // Wait for Service Worker precache completion so offline reload has all hashed JS/CSS/WASM assets
    await expect(appRoot).toHaveAttribute('data-sw-ready', 'true', { timeout: 15_000 });
    await expect(page.getByTestId('offline-status-badge')).toContainText('Offline Ready');

    // 3. Create a new 24x24 sprite ("Knight Helm")
    await page.getByTestId('new-sprite-tab-btn').click();
    await expect(page.getByTestId('new-sprite-modal')).toBeVisible();
    await page.getByTestId('new-sprite-name').fill('Knight Helm');
    await page.getByTestId('new-sprite-width').fill('24');
    await page.getByTestId('new-sprite-height').fill('24');
    await page.getByTestId('confirm-new-sprite').click();
    await expect(page.getByTestId('canvas-dimensions-readout')).toHaveText('24×24');

    // 4. Enable Horizontal Symmetry, set Primary Hex, and draw on the canvas
    await page.getByTestId('toggle-symmetry-h').click();
    const hexInput = page.getByTestId('primary-hex-input');
    await hexInput.fill('#FF3366FF');
    await hexInput.press('Enter');

    const canvas = page.getByTestId('sprite-canvas');
    const box = await canvas.boundingBox();
    expect(box).not.toBeNull();
    if (box) {
      const cx = box.x + box.width * 0.45;
      const cy = box.y + box.height * 0.5;
      await page.mouse.move(cx, cy);
      await page.mouse.down();
      await page.mouse.move(cx + 24, cy + 16, { steps: 5 });
      await page.mouse.up();
    }

    // 5. Add Layer, Add Frame, Create Animation Tag, and Apply Shift+O Pixel Outline FX
    await page.getByTestId('add-layer-btn').click();
    await page.getByTestId('add-frame-btn').click();

    await page.getByTestId('open-add-tag-btn').click();
    await page.getByTestId('new-tag-name-input').fill('Run');
    await page.getByTestId('confirm-add-tag-btn').click();
    await expect(page.getByTestId('tag-pill-Run')).toBeVisible();

    // Return to Layer 1 / Frame 0 where pixels were drawn and apply Pixel Outline FX (Shift+O)
    await page.getByTestId('cel-1-0').click();
    await page.keyboard.press('Shift+O');
    await expect(page.getByTestId('apply-fx-btn')).toBeVisible();
    await page.getByTestId('apply-fx-btn').click();

    // Test Undo & Redo via Menu/Shortcuts
    await page.keyboard.press('ControlOrMeta+z');
    await page.keyboard.press('ControlOrMeta+Shift+z');

    // 6. Export Sprite Sheet PNG + JSON, Animated GIF, and .aseprite Binary — verify magic headers!
    await page.getByTestId('open-export-modal').click();
    await expect(page.getByTestId('export-modal')).toBeVisible();

    // 6a. Sprite Sheet PNG
    const [sheetPngDownload] = await Promise.all([
      page.waitForEvent('download'),
      page.getByTestId('download-spritesheet-png-btn').click(),
    ]);
    const sheetPngPath = await sheetPngDownload.path();
    expect(sheetPngPath).toBeTruthy();
    const pngBytes = readFileSync(sheetPngPath!);
    expect(Array.from(pngBytes.subarray(0, 4))).toEqual([0x89, 0x50, 0x4e, 0x47]);

    // 6b. Sprite Sheet JSON
    const [sheetJsonDownload] = await Promise.all([
      page.waitForEvent('download'),
      page.getByTestId('download-spritesheet-json-btn').click(),
    ]);
    const sheetJsonText = readFileSync((await sheetJsonDownload.path())!, 'utf-8');
    const parsedMeta = JSON.parse(sheetJsonText) as {
      meta: { app: string; frameTags: Array<{ name: string }> };
    };
    expect(parsedMeta.meta.app).toContain('SpriteStudio');
    expect(parsedMeta.meta.frameTags.some((t) => t.name === 'Run')).toBe(true);

    // 6c. Animated GIF
    await page.getByTestId('export-tab-gif').click();
    const [gifDownload] = await Promise.all([
      page.waitForEvent('download'),
      page.getByTestId('download-gif-btn').click(),
    ]);
    const gifBytes = readFileSync((await gifDownload.path())!);
    expect(gifBytes.subarray(0, 6).toString('ascii')).toBe('GIF89a');

    // 6d. Native Aseprite (.aseprite) binary
    await page.getByTestId('export-tab-aseprite').click();
    const [aseDownload] = await Promise.all([
      page.waitForEvent('download'),
      page.getByTestId('download-aseprite-btn').click(),
    ]);
    const asePath = (await aseDownload.path())!;
    const aseBytes = readFileSync(asePath);
    // Aseprite header magic word at bytes 4..6 is 0xA5E0 (little-endian: 0xE0, 0xA5)
    expect(aseBytes[4]).toBe(0xe0);
    expect(aseBytes[5]).toBe(0xa5);

    // Close Export modal
    await page.keyboard.press('Escape');

    // 6e. Re-import the exported .aseprite binary into a fresh tab and verify lossless metadata
    await page.getByTestId('open-file-input').setInputFiles(asePath);
    await expect(page.getByTestId('canvas-dimensions-readout')).toHaveText('24×24');
    await expect(page.getByTestId('tag-pill-Run')).toBeVisible();

    // Allow debounced IndexedDB auto-save to flush completely
    await page.waitForTimeout(400);

    // 7. TRUE OFFLINE RELOAD VERIFICATION:
    // Sever all network access, perform a full browser reload, and verify WASM + IndexedDB restore!
    await context.setOffline(true);
    await page.reload({ waitUntil: 'domcontentloaded' });

    await expect(page.getByTestId('spritestudio-app')).toBeVisible({ timeout: 15_000 });
    await expect(page.getByTestId('offline-status-badge')).toContainText('Offline Mode');
    await expect(page.getByTestId('canvas-dimensions-readout')).toHaveText('24×24');
    await expect(page.getByTestId('tag-pill-Run')).toBeVisible();

    // Draw & open Command Palette while completely offline
    const offlineBox = await page.getByTestId('sprite-canvas').boundingBox();
    if (offlineBox) {
      await page.mouse.click(offlineBox.x + offlineBox.width / 2, offlineBox.y + offlineBox.height / 2);
    }
    await page.getByTestId('open-command-palette').click();
    await expect(page.getByTestId('command-palette-modal')).toBeVisible();
    await page.keyboard.press('Escape');

    await context.setOffline(false);
    expect(pageErrors).toEqual([]);
  });

  test('exercises Marquee Selection, Floating RotSprite Transform, Tiled Mode, Tilemap Layer, Zen Mode, and SVG export', async ({
    page,
  }) => {
    const pageErrors: string[] = [];
    page.on('pageerror', (err) => pageErrors.push(err.message));

    await page.goto('/');
    await expect(page.getByTestId('spritestudio-app')).toBeVisible();

    // Select All -> Copy -> Paste Floating Selection -> Rotate with RotSprite -> Commit
    await page.keyboard.press('ControlOrMeta+a');
    await page.keyboard.press('ControlOrMeta+c');
    await page.keyboard.press('ControlOrMeta+v');

    const angleInput = page.getByTestId('floating-angle-input');
    await expect(angleInput).toBeVisible();
    await angleInput.fill('30');
    await page.getByTestId('commit-floating-btn').click();
    await expect(angleInput).toBeHidden();

    // Switch to Seamless 3x3 Tiled Mode
    await page.getByTestId('tiled-mode-select').selectOption('both');

    // Switch Palette Preset to PICO-8
    await page.getByTestId('palette-preset-select').selectOption('pico-8');

    // Toggle Zen Focus Mode (Tab) off and back on
    await page.keyboard.press('Tab');
    await expect(page.getByTestId('timeline-dock')).toBeHidden();
    await page.keyboard.press('Tab');
    await expect(page.getByTestId('timeline-dock')).toBeVisible();

    // Export Crisp RLE Vector SVG
    await page.getByTestId('open-export-modal').click();
    await page.getByTestId('export-tab-svg').click();
    const [svgDownload] = await Promise.all([
      page.waitForEvent('download'),
      page.getByTestId('download-svg-btn').click(),
    ]);
    const svgText = readFileSync((await svgDownload.path())!, 'utf-8');
    expect(svgText).toContain('<svg');
    expect(svgText).toContain('crispEdges');
    await page.keyboard.press('Escape');

    expect(pageErrors).toEqual([]);
  });
});
