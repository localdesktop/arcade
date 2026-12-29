import React from "react";
import { Lid, Top, usePlace } from "@site/src/components/shell";

export default function Navbar() {
  const { isHome, at } = usePlace();
  if (isHome) return null;
  return (
    <>
      <Top />
      {at === 0 && <Lid i={0} current />}
    </>
  );
}
