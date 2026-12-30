# MuPDF

Cobalt's PDF worker uses MuPDF 1.28.7, copyright Artifex Software, Inc.
and contributors, under the GNU Affero General Public License, version 3
or later. The distribution includes third-party components with their own
notices in the source archive.

[Upstream source archive](https://github.com/ArtifexSoftware/mupdf-downloads/releases/download/1.28.7/mupdf-1.28.7-source.tar.gz)

The Cobalt release source contains the worker and its build script under
`tools/pdf`. Build with `tools/pdf/build.sh arm` and an ARM musl compiler,
or `tools/pdf/build.sh native target/debug/cobalt-pdf` for the simulator.
The script verifies the archive's SHA-256 before extraction.


Portions of this software are copyright © 1996–2026 The FreeType Project
(www.freetype.org). All rights reserved. This software is based in part on
the work of the Independent JPEG Group. The device package includes the
component notices in `licenses/MUPDF-COMPONENTS.txt`.
