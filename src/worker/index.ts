import { createApp } from './app';

export { KeyIndex } from './key-index';
export { SpriteSession } from './sprite-session';

const app = createApp();

export default {
  fetch: app.fetch,
} satisfies ExportedHandler<Env>;
