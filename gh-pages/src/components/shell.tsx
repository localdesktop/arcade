import React, { type CSSProperties } from "react";
import Link from "@docusaurus/Link";
import { useLocation } from "@docusaurus/router";
import useBaseUrl from "@docusaurus/useBaseUrl";
import useDocusaurusContext from "@docusaurus/useDocusaurusContext";
import { BEAR } from "./bear";

export const SECTIONS = [
  { id: "manual", label: "User manual", to: "/manual/installing-games" },
  { id: "download", label: "Download", to: "/#download" },
];

/** Whether the page is in the app or is the home page, and which of the sections it is in. */
export function usePlace() {
  const { pathname } = useLocation();
  const manual = useBaseUrl("/manual/");
  const isInApp = useDocusaurusContext().siteConfig.customFields!.isInApp as boolean;
  return { isInApp, isHome: pathname === useBaseUrl("/"), at: pathname.startsWith(manual) ? 0 : -1 };
}

export const css = (vars: Record<string, string | number>) => vars as CSSProperties;

const behavior = () => (matchMedia("(prefers-reduced-motion: reduce)").matches ? "auto" : "smooth");

export function Top({ covers = 0, clear = false }: { covers?: number; clear?: boolean }) {
  return (
    <header className="navbar" data-clear={clear || undefined} style={css({ "--n": covers })}>
      <Link to="/" className="ld-home-link" onClick={() => scrollTo({ top: 0, behavior: behavior() })}>
        <svg viewBox="236 200 568 412" fill="currentColor" fillRule="evenodd" aria-hidden="true">
          <path d={BEAR} />
        </svg>
        Local Desktop Arcade
      </Link>
    </header>
  );
}

export function Lid({ i, current, here = false }: { i: number; current: boolean; here?: boolean }) {
  const { id, label, to } = SECTIONS[i];
  return (
    <Link
      to={here ? `#${id}` : to}
      className="ld-lid"
      style={css({ "--j": i })}
      aria-current={current ? "page" : undefined}
      onClick={
        here
          ? (e) => {
              e.preventDefault();
              document.getElementById(id)?.scrollIntoView({ behavior: behavior() });
            }
          : undefined
      }
    >
      {label}
    </Link>
  );
}
