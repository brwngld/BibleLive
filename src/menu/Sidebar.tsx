import { Fragment, useState } from "react";
import { displayApi, type DisplayProfile } from "../display/api";
import Icon, { type IconName } from "../Icon";
import Popover from "../Popover";
import type { SettingsSection } from "../settings/SettingsPage";

export type Tab = "library" | "displays" | "voice" | "live" | "settings";

/** Pages in sidebar order; Ctrl+1…5 follow the same order. */
export const PAGES: { tab: Tab; label: string; icon: IconName }[] = [
  { tab: "library", label: "Library", icon: "book" },
  { tab: "displays", label: "Displays", icon: "screen" },
  { tab: "voice", label: "Voice", icon: "mic" },
  { tab: "live", label: "Live Service", icon: "live" },
  { tab: "settings", label: "Settings", icon: "sliders" },
];

export type MenuAction =
  | { kind: "go"; tab: Tab; section?: SettingsSection }
  | { kind: "import" }
  | { kind: "applyProfile"; name: string }
  | { kind: "blankAll"; blank: boolean }
  | { kind: "openDataFolder" }
  | { kind: "backup" }
  | { kind: "restore" }
  | { kind: "shortcuts" }
  | { kind: "exit" };

/** Page switching, with everything occasional behind one Menu button. */
export default function Sidebar({
  tab,
  onAction,
}: {
  tab: Tab;
  onAction: (a: MenuAction) => void;
}) {
  const [layouts, setLayouts] = useState<DisplayProfile[]>([]);

  const groups: [string, MenuAction][][] = [
    [
      ["Blank all displays", { kind: "blankAll", blank: true }],
      ["Restore all displays", { kind: "blankAll", blank: false }],
    ],
    layouts.map((l) => [`Use layout “${l.name}”`, { kind: "applyProfile", name: l.name }]),
    [
      ["Import content…", { kind: "import" }],
      ["Back up data…", { kind: "backup" }],
      ["Restore from backup…", { kind: "restore" }],
      ["Open data folder", { kind: "openDataFolder" }],
    ],
    [
      ["Microphone test", { kind: "go", tab: "settings", section: "test" }],
      ["Keyboard shortcuts", { kind: "shortcuts" }],
      ["About BibleLive", { kind: "go", tab: "settings", section: "about" }],
    ],
    [["Exit", { kind: "exit" }]],
  ];

  return (
    <div className="sidebar">
      <span className="brand-mark" title="BibleLive">
        B
      </span>
      <nav aria-label="Pages">
        {PAGES.map((p, i) => (
          <button
            key={p.tab}
            aria-current={tab === p.tab ? "page" : undefined}
            title={`Ctrl+${i + 1}`}
            onClick={() => onAction({ kind: "go", tab: p.tab })}
          >
            <Icon name={p.icon} />
            {p.label}
          </button>
        ))}
      </nav>
      <Popover
        className="app-menu"
        label={
          <>
            <Icon name="menu" />
            Menu
          </>
        }
        // Fetched on open: the freshest list without polling.
        onOpen={() => displayApi.profiles().then(setLayouts).catch(() => setLayouts([]))}
      >
        {(close) =>
          groups
            .filter((g) => g.length > 0)
            .map((g, i) => (
              <Fragment key={i}>
                {i > 0 && <hr />}
                {g.map(([label, action]) => (
                  <button
                    key={label}
                    onClick={() => {
                      close();
                      onAction(action);
                    }}
                  >
                    {label}
                  </button>
                ))}
              </Fragment>
            ))
        }
      </Popover>
    </div>
  );
}
