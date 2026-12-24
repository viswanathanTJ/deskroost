import { Fragment, memo, useMemo } from "react";
import { languageOf, painter, type Piece } from "../code";

/** Longer ones stay plain, or the page would become slow. */
const MOST = 300_000;

export const Pieces = ({ of }: { of: Piece[] }) => of.map(([kind, text], i) => (kind ? <span key={i} className={`k-${kind}`}>{text}</span> : <Fragment key={i}>{text}</Fragment>));

/** The text of a file in colours. */
export const Painted = memo(function Painted({ path, text }: { path: string; text: string }) {
  const lines = useMemo(() => {
    const l = text.length <= MOST ? languageOf(path) : null;
    return l && text.split("\n").map(painter(l));
  }, [path, text]);
  if (!lines) return text;
  return lines.map((line, i) => (
    <Fragment key={i}>
      {i > 0 && "\n"}
      <Pieces of={line} />
    </Fragment>
  ));
});
