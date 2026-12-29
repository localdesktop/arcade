import React, { useEffect, useState } from "react";
import Head from "@docusaurus/Head";
import Link from "@docusaurus/Link";
import useBrokenLinks from "@docusaurus/useBrokenLinks";
import useDocusaurusContext from "@docusaurus/useDocusaurusContext";
import { usePluginData } from "@docusaurus/useGlobalData";
import type { PropSidebarItem } from "@docusaurus/plugin-content-docs";
import Heading from "@theme/Heading";
import Layout from "@theme/Layout";
import MDXContent from "@theme/MDXContent";
import InstallingGames from "@site/manual/01-installing-games.md";
import Pages from "@site/src/components/pages";
import Phone from "@site/src/components/phone";
import { Lid, SECTIONS, Top, css } from "@site/src/components/shell";

const TITLE = "Local Desktop Arcade: Windows games on Android";

/** The section in the middle of the screen, and how many of them the title bars at the top cover. */
function useScroll() {
  const [place, setPlace] = useState({ at: -1, stuck: 0 });
  useEffect(() => {
    const look = () => {
      const parts = SECTIONS.map(({ id }) => document.getElementById(id)!);
      const top = (part: HTMLElement) => part.getBoundingClientRect().top;
      const at = parts.filter((part) => top(part) <= innerHeight / 2).length - 1;
      const under = (part: HTMLElement) => top(part) <= parseFloat(getComputedStyle(part).scrollMarginTop) + 2;
      const stuck = Math.max(0, parts.filter(under).length - 1);
      setPlace((old) => (old.at === at && old.stuck === stuck ? old : { at, stuck }));
    };
    look();
    addEventListener("scroll", look, { passive: true });
    addEventListener("resize", look);
    return () => {
      removeEventListener("scroll", look);
      removeEventListener("resize", look);
    };
  }, []);
  return place;
}

export default function Home() {
  const { tagline, customFields } = useDocusaurusContext().siteConfig;
  const { repositoryUrl } = customFields as Record<string, string>;
  const pages = usePluginData("pages") as PropSidebarItem[];
  const { at, stuck } = useScroll();
  const { collectAnchor } = useBrokenLinks();
  SECTIONS.forEach(({ id }) => collectAnchor(id));

  const get = (
    <Link className="ld-get" to={repositoryUrl}>
      Soon on Google Play
    </Link>
  );
  const parts = [
    <div className="ld-manual">
      <Pages items={pages} path={pages[0].type === "link" ? pages[0].href : ""} />
      <article className="ld-page markdown">
        <Heading as="h2" className="ld-title">
          Installing games
        </Heading>
        <MDXContent>
          <InstallingGames />
        </MDXContent>
      </article>
    </div>,
    <div className="container">
      <Heading as="h2" className="ld-title">
        Download
      </Heading>
      <ul>
        <li>Android 8 or newer</li>
        <li>64-bit ARM chip (arm64)</li>
        <li>2 GB of free storage</li>
      </ul>
      {get}
      <div className="ld-links">
        <Link to={repositoryUrl}>GitHub</Link>
        <Link to={`${repositoryUrl}/issues`}>Report a bug</Link>
        <Link to="https://localdesktop.github.io">Local Desktop</Link>
        <Link to="/privacy">Privacy</Link>
      </div>
    </div>,
  ];

  return (
    <Layout description={tagline}>
      <Head>
        <title>{TITLE}</title>
        <meta property="og:title" content={TITLE} />
      </Head>
      <Top covers={stuck} clear={at < 0} />
      <main>
        <Phone>
          <Heading as="h1">Play your Windows games on Android.</Heading>
          {get}
        </Phone>
        {SECTIONS.map(({ id, label }, i) => (
          <React.Fragment key={id}>
            <Lid i={i} current={i === at} here />
            <section id={id} className="ld-paper" style={css({ "--j": i })} aria-label={label}>
              {parts[i]}
            </section>
          </React.Fragment>
        ))}
      </main>
    </Layout>
  );
}
