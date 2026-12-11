# PnP file-set parity: what the decisive experiment shows

The plan's leading root cause for a tsrs-only file set on a manifest project was a dropped
config base directory in the followed-package type-root computation, with the experiment
"running from the package's own directory should collapse the tsrs-only file set". Run against a
large private monorepo (paths masked), on the same target and the same two binaries:

| run | listed files | inside `.zip` | bundled libs | errors |
| --- | --- | --- | --- | --- |
| reference, `-p <package>` from the repository root | 513 | 357 | 93 | 0 |
| reference, from the package's own directory | 513 | 357 | 93 | 0 |
| tsrs, `-p <package>` from the repository root | 516 | 357 | 96 | 0 |
| tsrs, from the package's own directory | 516 | 357 | 96 | 0 |

Findings:

- Running from the package's own directory **changes nothing** for either binary, so the
  base-directory hypothesis is not what produces any difference here.
- The project file sets are **identical**: 420 files each, of which **357 sit inside `.zip`
  archives** in both arms. Nothing is over-resolved, and nothing is missed.
- The only difference is three bundled library files that tsrs includes and the reference build
  does not (`lib.esnext.iterator.d.ts`, `lib.esnext.modulesource.d.ts`,
  `lib.esnext.promise.d.ts`). Those are the newer library declarations this port implements and
  the capability table already documents, so the difference is the library set's provenance, not
  resolution.

The earlier "tsrs-only file set" measurement came from a run whose current directory was a
different spelling of the repository tree; from the canonical spelling the reference resolves the
same project there, which is why its listing collapsed to a fraction of the files.

No code change follows from this. The listFiles comparison is the pin: it is reproducible with
`--noEmit -p <package> --listFiles` from the repository root and with `--noEmit --listFiles`
from the package directory, for both binaries, and the existing manifest fixtures (program
contents asserted file by file) cover the fixture-scale shape.
