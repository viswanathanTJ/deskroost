// What can be pressed after the prefix. It says so at once, and lists the keys for whoever waits a moment.

import { useEffect, useState } from "react";
import { chordName } from "./chords";
import { GROUPS, rowsFor, shownKeys } from "./command-keys";
import { placeNow, runKey } from "./keys";
import { useApp } from "./state";


export function KeyList() {
  const prefix = useApp((s) => s.look.labels[0] ?? "");
  const [all, setAll] = useState(false);
  useEffect(() => {
    const show = () => setAll(true);
    addEventListener("deskroost-keylist", show);
    return () => removeEventListener("deskroost-keylist", show);
  }, []);
  const place = placeNow();
  const rows = rowsFor(place);
  return (
    <div id="keylist" role="status">
      <p>
        <kbd>{chordName(prefix)}</kbd> <b>{all ? "then one key" : "Type a label"}</b> {!all && <><kbd>Space</kbd> <span className="mut">all keys</span> </>}<kbd>Esc</kbd> <span className="mut">back to typing</span>
      </p>
      {all && (
        <div className="klcols">
          {GROUPS.filter((g) => rows.some((r) => r.group === g)).map((g) => (
            <section key={g} aria-label={g}>
              <h3>{g}</h3>
              {rows
                .filter((r) => r.group === g)
                .map((r) =>
                  // Only the keyboard can say which of several keys is meant.
                  r.shown ? (
                    <p className="klrow" key={r.does}>
                      <kbd>{shownKeys(r)}</kbd>
                      {r.what[place]}
                    </p>
                  ) : (
                    <button className="klrow" key={r.does} tabIndex={-1} onClick={() => runKey(r.does)}>
                      <kbd>{shownKeys(r)}</kbd>
                      {r.what[place]}
                    </button>
                  ),
                )}
            </section>
          ))}
        </div>
      )}
    </div>
  );
}
