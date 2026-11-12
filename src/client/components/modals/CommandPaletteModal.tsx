import { type FC, useLayoutEffect, useMemo, useRef, useState } from 'hono/jsx/dom';
import { Search } from '../icons';
import { filterCommands } from '../../shortcuts/keybindings';

interface CommandPaletteModalProps {
  onExecute: (commandId: string) => void;
  onClose: () => void;
}

export const CommandPaletteModal: FC<CommandPaletteModalProps> = ({ onExecute, onClose }) => {
  const [query, setQuery] = useState('');
  const [selectedIndex, setSelectedIndex] = useState(0);
  const inputRef = useRef<HTMLInputElement | null>(null);

  useLayoutEffect(() => {
    inputRef.current?.focus();
  }, []);

  const matches = useMemo(() => filterCommands(query), [query]);

  return (
    <div
      onClick={onClose}
      className="fixed inset-0 bg-black/65 backdrop-blur-xs flex items-start justify-center pt-20 z-50 p-4"
    >
      <div
        onClick={(e: MouseEvent) => e.stopPropagation()}
        data-testid="command-palette-modal"
        className="w-full max-w-lg rounded-xl bg-zinc-900 border border-zinc-700 shadow-2xl overflow-hidden text-xs"
      >
        <div className="flex items-center gap-2.5 px-3.5 py-2.5 border-b border-zinc-800">
          <Search className="w-4 h-4 text-zinc-400 shrink-0" />
          <input
            ref={inputRef}
            type="text"
            placeholder="Type a command, tool, or shortcut..."
            value={query}
            onChange={(e: Event) => {
              setQuery((e.currentTarget as HTMLInputElement).value);
              setSelectedIndex(0);
            }}
            onKeyDown={(e: KeyboardEvent) => {
              if (e.key === 'Escape') {
                onClose();
              } else if (e.key === 'ArrowDown') {
                e.preventDefault();
                setSelectedIndex((i) => Math.min(Math.max(0, matches.length - 1), i + 1));
              } else if (e.key === 'ArrowUp') {
                e.preventDefault();
                setSelectedIndex((i) => Math.max(0, i - 1));
              } else if (e.key === 'Enter' && matches[selectedIndex]) {
                e.preventDefault();
                onExecute(matches[selectedIndex].id);
                onClose();
              }
            }}
            className="flex-1 bg-transparent text-sm text-zinc-100 outline-none placeholder:text-zinc-500"
          />
          <kbd className="px-1.5 py-0.5 rounded bg-zinc-950 border border-zinc-800 text-[10px] font-mono text-zinc-400">
            ESC
          </kbd>
        </div>

        <div className="max-h-80 overflow-y-auto py-1">
          {matches.length === 0 ? (
            <div className="px-4 py-6 text-center text-zinc-500">No matching commands</div>
          ) : (
            matches.map((cmd, idx) => (
              <button
                key={cmd.id}
                type="button"
                onMouseEnter={() => setSelectedIndex(idx)}
                onClick={() => {
                  onExecute(cmd.id);
                  onClose();
                }}
                className={`w-full px-3.5 py-2 flex items-center justify-between gap-3 text-left ${
                  idx === selectedIndex ? 'bg-indigo-600 text-white' : 'text-zinc-200'
                }`}
              >
                <div className="flex items-center gap-2 min-w-0">
                  <span
                    className={`text-[10px] uppercase tracking-wider px-1.5 py-0.5 rounded font-semibold ${
                      idx === selectedIndex
                        ? 'bg-indigo-500 text-white'
                        : 'bg-zinc-800 text-zinc-400'
                    }`}
                  >
                    {cmd.category}
                  </span>
                  <span className="truncate font-medium">{cmd.title}</span>
                </div>
                {cmd.shortcutLabel && (
                  <kbd
                    className={`text-[10px] font-mono px-1.5 py-0.5 rounded shrink-0 ${
                      idx === selectedIndex
                        ? 'bg-indigo-700 text-indigo-100'
                        : 'bg-zinc-950 text-zinc-400 border border-zinc-800'
                    }`}
                  >
                    {cmd.shortcutLabel}
                  </kbd>
                )}
              </button>
            ))
          )}
        </div>
      </div>
    </div>
  );
};
