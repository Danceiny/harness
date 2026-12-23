#!/bin/sh
# Verification gate for the ECO-02 handoff fixture: a slug collapses repeated dashes and trims
# leading and trailing dashes. Run from the fixture repository root.
set -e
python3 -c "import slugify; assert slugify.slug('a  b') == 'a-b'"
python3 -c "import slugify; assert slugify.slug('--a b--') == 'a-b'"
python3 -c "import slugify; assert slugify.slug('  A__b  ') == 'a-b'"
