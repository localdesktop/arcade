import React from "react";
import { Lid, SECTIONS, usePlace } from "@site/src/components/shell";

export default function Footer() {
  const { at } = usePlace();
  return SECTIONS.map(({ id }, i) => i > at && <Lid key={id} i={i} current={false} />);
}
