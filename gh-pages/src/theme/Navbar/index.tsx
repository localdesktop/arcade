import React from "react";
import { Lid, Top, usePlace } from "@site/src/components/shell";

export default function Navbar() {
  const { isInApp, isHome, at } = usePlace();
  if (isInApp) {
    return (
      <header className="navbar" data-clear>
        <a className="ld-back" aria-label="Library" href="arcade:library">
          <svg viewBox="0 0 24 24" aria-hidden="true">
            <path d="M19 12H5M11.5 5.5 5 12l6.5 6.5" />
          </svg>
        </a>
      </header>
    );
  }
  if (isHome) return null;
  return (
    <>
      <Top />
      {at === 0 && <Lid i={0} current />}
    </>
  );
}
