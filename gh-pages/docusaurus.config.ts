import type { Config, PluginModule } from "@docusaurus/types";
import type * as Preset from "@docusaurus/preset-classic";
import type { LoadedContent, PropSidebarItem } from "@docusaurus/plugin-content-docs";

const repositoryUrl = "https://github.com/localdesktop/arcade";

/** For the app, which packs the manual: it opens as a file, without the home page. */
const isInApp = !!process.env.IN_APP;

/** The pages of the manual, which the home page lists too. */
const pages: PluginModule = () => ({
  name: "pages",
  async allContentLoaded({ allContent, actions }) {
    const { loadedVersions } = allContent["docusaurus-plugin-content-docs"]!.default as LoadedContent;
    const docs = [...loadedVersions[0].docs].sort((a, b) => a.sidebarPosition! - b.sidebarPosition!);
    actions.setGlobalData(
      docs.map(({ title, permalink }): PropSidebarItem => ({ type: "link", label: title, href: permalink })),
    );
  },
});

const config: Config = {
  title: "Local Desktop Arcade",
  tagline: "Local Desktop Arcade is a free, open-source Android app that plays Windows games on phones and tablets.",
  favicon: "img/icon.png",
  url: "https://localdesktop.github.io",
  // GitHub serves the site below the name of the repository.
  baseUrl: `${process.env.BASE_PATH ?? ""}/`,
  trailingSlash: true,
  future: { experimental_router: isInApp ? "hash" : "browser" },

  onBrokenLinks: "throw",
  onBrokenAnchors: "throw",
  onBrokenMarkdownLinks: "throw",

  presets: [
    [
      "classic",
      {
        docs: {
          path: "manual",
          routeBasePath: "manual",
          sidebarPath: "./sidebars.ts",
          sidebarCollapsible: false,
          breadcrumbs: false,
          editUrl: isInApp ? undefined : `${repositoryUrl}/tree/main/gh-pages/`,
        },
        blog: false,
        pages: { exclude: isInApp ? ["index.tsx"] : [] },
        theme: { customCss: "./src/css/custom.css" },
      } satisfies Preset.Options,
    ],
  ],
  plugins: [pages],

  clientModules: ["@fontsource/michroma/latin-400.css", "@fontsource-variable/saira/wght.css"].map((path) =>
    require.resolve(path),
  ),

  themeConfig: {
    image: "img/library.webp",
    colorMode: { disableSwitch: true },
  } satisfies Preset.ThemeConfig,

  customFields: { repositoryUrl, isInApp },
};

export default config;
