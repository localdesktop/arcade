import React, { useState, type ReactNode } from "react";
import useBaseUrl from "@docusaurus/useBaseUrl";
import { css } from "./shell";
import s from "./phone.module.css";

const GAMES = [
  { id: "frozen-bubble", name: "Frozen Bubble" },
  { id: "lbreakouthd", name: "LBreakoutHD" },
  { id: "openttd", name: "OpenTTD" },
];

/** The library of Local Desktop Arcade on a phone, where the covers play. */
export default function Phone({ children }: { children: ReactNode }) {
  const [game, setGame] = useState<string>();
  const img = useBaseUrl("/img/");
  return (
    <section className={s.hero} aria-label="Local Desktop Arcade">
      <div className={s.text}>{children}</div>
      <div className={s.room}>
        <div className={s.phone}>
          <img src={`${img}library.webp`} alt="Covers of three games" />
          {GAMES.map(({ id, name }, i) => (
            <button
              key={id}
              type="button"
              className={s.cover}
              style={css({ "--i": i })}
              aria-label={`Play ${name}`}
              onClick={() => setGame(id)}
            />
          ))}
          {game && (
            <>
              <video
                key={game}
                src={`${img}${game}.mp4`}
                poster={`${img}${game}.webp`}
                autoPlay
                loop
                muted
                playsInline
              />
              <button type="button" className={s.back} aria-label="Library" onClick={() => setGame(undefined)}>
                <svg viewBox="0 0 24 24" aria-hidden="true">
                  <path d="M4 4h7v7H4zM13 4h7v7h-7zM4 13h7v7H4zM13 13h7v7h-7z" />
                </svg>
              </button>
            </>
          )}
        </div>
      </div>
    </section>
  );
}
