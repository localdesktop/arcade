import React from "react";
import Layout from "@theme-original/Layout";
import type { Props } from "@theme/Layout";
import { SECTIONS, css, usePlace } from "@site/src/components/shell";

export default function LayoutWrapper(props: Props) {
  const { isHome, at } = usePlace();
  return (
    <div className="ld" style={css({ "--j": Math.max(0, at), "--count": SECTIONS.length })}>
      <Layout {...props} noFooter={isHome} wrapperClassName={isHome ? "ld-home" : "ld-paper"} />
    </div>
  );
}
