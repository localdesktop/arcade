import React, { useState, type ReactNode } from "react";
import s from "./finder.module.css";

/** Each with the files as `path size`, in MB. */
const SAMPLES = {
  "A game's folder": [
    "SpaceFarm/SpaceFarm.exe 4.2",
    "SpaceFarm/LevelEditor.exe 1.1",
    "SpaceFarm/Setup.exe 0.3",
    "SpaceFarm/unins000.exe 0.7",
    "SpaceFarm/redist/dxsetup.exe 0.5",
  ],
  "A download": ["SpaceFarm-Installer.exe 38", "Extras/Wallpapers.exe 2.4", "Readme.exe 0.2"],
  "A disc": ["autorun.inf 0", "Setup.exe 0.9", "Data/SpaceFarm.exe 4.2", "DirectX/dxsetup.exe 0.5"],
};
type Sample = keyof typeof SAMPLES;

/** `best` in the app's `games.rs`, and why the others aren't it. */
function find(files: string[]) {
  const isDisc = files.some((file) => file.startsWith("autorun.inf"));
  const all = files.map((file) => {
    const [path, size] = file.split(" ");
    const isHelper = !/\.exe$/.test(path) || /unins|redist|dxsetup|readme/i.test(path);
    return { path, size: Number(size), depth: path.split("/").length, isHelper, installs: /setup|install/i.test(path) };
  });
  const sorted = all.filter((it) => !it.isHelper).sort((a, b) => a.depth - b.depth || b.size - a.size);
  const game = sorted.find((it) => !it.installs);
  // Next to a game, a "Setup" is for its settings.
  const installer = sorted.find((it) => it.installs && (isDisc || !/setup/i.test(it.path)));
  const isGame = !!game && (!installer || (!isDisc && (game.depth < installer.depth || game.size > installer.size)));
  const best = isGame ? game : installer!;
  const why = (it: (typeof all)[number]) => {
    if (it === best) return isGame ? "starts the game" : "runs first";
    if (it.isHelper) return it.path.endsWith(".inf") ? "marks a disc" : "helper";
    if (it.installs) return "for settings";
    return it.depth > best.depth ? "further down" : "smaller";
  };
  return all.map((it) => ({ ...it, isBest: it === best, why: why(it) }));
}

export default function Finder({ children }: { children: ReactNode }) {
  const [sample, setSample] = useState<Sample>("A game's folder");
  return (
    <>
      <div className={s.finder}>
        <div className={s.rules}>
          {(Object.keys(SAMPLES) as Sample[]).map((name) => (
            <label key={name}>
              <input type="radio" name="finder" checked={name === sample} onChange={() => setSample(name)} />
              {name}
            </label>
          ))}
        </div>
        <ol aria-live="polite">
          {find(SAMPLES[sample]).map(({ path, size, isBest, why }) => (
            <li key={path} data-on={isBest || undefined}>
              {isBest && (
                <svg viewBox="0 0 24 24" aria-hidden="true">
                  <path d="M8 5l11 7-11 7z" />
                </svg>
              )}
              <code>{path}</code>
              <span>{size > 0 && `${size} MB`}</span>
              <span>{why}</span>
            </li>
          ))}
        </ol>
      </div>
      {children}
    </>
  );
}
