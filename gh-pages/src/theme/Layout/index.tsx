import React from "react";
import Layout from "@theme-original/Layout";
import type { Props } from "@theme/Layout";
import { SECTIONS, css, usePlace } from "@site/src/components/shell";

export default function LayoutWrapper(props: Props) {
  const { isInApp, isHome, at } = usePlace();
  return (
    <div className={isInApp ? "ld ld-app" : "ld"} style={css({ "--j": Math.max(0, at), "--count": SECTIONS.length })}>
      <Layout {...props} noFooter={isHome || isInApp} wrapperClassName={isHome ? "ld-home" : "ld-paper"} />
    </div>
  );
}
