# Publish paths

`scripts/review-check.sh --subjects releases --subjects notes` reads the notes from every named directory that exists; a repository without one of them simply has no notes there. Each repository keeps its own publish tool (`[tools.publish]`), and its gate runs the same check line with the id appended.
