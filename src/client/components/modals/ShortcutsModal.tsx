import type { FC } from 'hono/jsx/dom';
import { X } from '../icons';
import { COMMAND_REGISTRY } from '../../shortcuts/keybindings';

interface ShortcutsModalProps {
  onClose: () => void;
}

export const ShortcutsModal: FC<ShortcutsModalProps> = ({ onClose }) => {
  const withShortcuts = COMMAND_REGISTRY.filter((c) => Boolean(c.shortcutLabel));

  return (
    <div
      onClick={onClose}
      className="fixed inset-0 bg-black/70 backdrop-blur-xs flex items-center justify-center z-50 p-4"
    >
      <div
        onClick={(e: MouseEvent) => e.stopPropagation()}
        className="w-full max-w-2xl rounded-xl bg-zinc-900 border border-zinc-700 shadow-2xl overflow-hidden flex flex-col max-h-[82vh] text-xs"
      >
        <div className="px-4 py-3 border-b border-zinc-800 flex items-center justify-between">
          <h2 className="text-sm font-semibold text-zinc-100">
            Aseprite-Compatible Keyboard Shortcuts
          </h2>
          <button
            type="button"
            onClick={onClose}
            className="p-1 rounded hover:bg-zinc-800 text-zinc-400"
          >
            <X className="w-4 h-4" />
          </button>
        </div>

        <div className="p-4 overflow-y-auto grid grid-cols-1 sm:grid-cols-2 gap-2">
          {withShortcuts.map((cmd) => (
            <div
              key={cmd.id}
              className="flex items-center justify-between px-2.5 py-1.5 rounded bg-zinc-950/70 border border-zinc-800/80"
            >
              <span className="text-zinc-300 truncate pr-2">{cmd.title}</span>
              <kbd className="px-1.5 py-0.5 rounded bg-zinc-900 border border-zinc-700 font-mono text-[10px] text-indigo-300 shrink-0">
                {cmd.shortcutLabel}
              </kbd>
            </div>
          ))}
        </div>
      </div>
    </div>
  );
};
