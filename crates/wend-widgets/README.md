# wend-widgets

The components wend's interface is built from. Each takes the data it shows and settings of its
own, draws into a `wend_term` canvas, and knows nothing of documents, language servers or the
config files.

- `notifications`: the messages that slide in at the top right, and their history.
- `window`: where a bordered window is on the screen.
- `outline`, `divider`, `text`: what a component too small for a text box draws with.
