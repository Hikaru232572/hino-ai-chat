PDF runtime bundled with hino AI Chat for Windows x64

pdfinfo.exe, pdftoppm.exe, and poppler.dll are Poppler 26.09.0 (GPL-2.0-or-later).
The Windows binaries are unmodified from Poppler Packaged for Windows
release v26.09.0-0:
https://github.com/oschwartz10612/poppler-windows/releases/tag/v26.09.0-0

The PDF runtime's source directory contains the Poppler source archive,
GPL license, and the conda-forge Windows build recipe, patches, and packaging
scripts for the original poppler-26.09.0-h924501e_0 package. The exact recipe
revision is 13d784d77510e73d6066a75a79cd8e6040a6a261:
https://github.com/conda-forge/poppler-feedstock/tree/13d784d77510e73d6066a75a79cd8e6040a6a261
The Windows repackaging script is available in the binary release's source:
https://github.com/oschwartz10612/poppler-windows/blob/v26.09.0-0/package.sh

share/poppler contains the upstream poppler-data 0.4.12 distribution,
including its own license texts and publisher notices:
https://poppler.freedesktop.org/poppler-data-0.4.12.tar.gz

The accompanying license files cover the following conda-forge binaries.
Each package is available at https://conda.anaconda.org/conda-forge/win-64/
with the filename shown. The package metadata contains upstream source URLs.

deflate.dll                     libdeflate-1.25-h1a1d4e4_1.conda
freetype.dll                    libfreetype6-2.14.3-hdbac1cb_2.conda
icudt78.dll, icuuc78.dll         icu-78.3-h5112557_2.conda
jpeg8.dll                       libjpeg-turbo-3.2.0-hfd05255_1.conda
lcms2.dll                       lcms2-2.19.1-hf2c6c5f_3.conda
Lerc.dll                        lerc-4.2.0-hd936e49_0.conda
libcrypto-3-x64.dll             openssl-3.6.4-hf411b9b_0.conda
libcurl.dll                     libcurl-8.22.0-hdb0ef4a_0.conda
liblzma.dll                     liblzma-5.8.3-hfd05255_1.conda
libpng16.dll                    libpng-1.6.58-hdc8cecf_1.conda
libssh2.dll                     libssh2-1.11.1-h734d217_1.conda
openjp2.dll                     openjpeg-2.5.4-h90fa87c_2.conda
psl-5.dll                       libpsl-0.23.1-h9b16d47_1.conda
tiff.dll                        libtiff-4.7.2-h8f73337_1.conda
zlib.dll                        libzlib-1.3.2-hfd05255_3.conda
zstd.dll                        zstd-1.5.7-h534d264_7.conda
msvcp140.dll, vcruntime140.dll,  vc14_runtime-14.51.36247-habf1de7_41.conda
  vcruntime140_1.dll

FreeType is provided under the FreeType License. This product uses the
FreeType font engine (www.freetype.org). Portions of this software are
copyright (c) The FreeType Project. All rights reserved.

The jpeg8.dll library is based in part on the work of the Independent JPEG Group.

psl-5.dll contains Public Suffix List data under MPL 2.0. Its applicable
source is in source/libpsl-0.23.1.tar.gz, list/public_suffix_list.dat.
https://www.mozilla.org/MPL/2.0/
