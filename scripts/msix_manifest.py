#!/usr/bin/env python3
import os, sys
src, dst = sys.argv[1:]
s = open(src, encoding="utf-8").read()
values = {"@MSIX_IDENTITY_NAME@": os.environ["MSIX_IDENTITY_NAME"], "@MSIX_PUBLISHER@": os.environ["MSIX_PUBLISHER"], "@MSIX_PUBLISHER_DISPLAY_NAME@": os.environ["MSIX_PUBLISHER_DISPLAY_NAME"], "@MSIX_VERSION@": os.environ["MSIX_VERSION"]}
for key, value in values.items(): s = s.replace(key, value)
if "@MSIX_" in s: raise SystemExit("unreplaced MSIX manifest placeholder")
open(dst, "w", encoding="utf-8", newline="").write(s)
