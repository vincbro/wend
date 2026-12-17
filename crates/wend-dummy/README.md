# wend-dummy

A gallery of what [wend](../../README.md) draws, for trying a feature of [`wend-term`](../wend-term/README.md) or [`wend-ui`](../wend-ui/README.md) without the editor behind it. It is not published.

## Example

From the root of the repo:

```sh
just dummy           # open the gallery on the first scene
just dummy <scene>   # open it on a scene
```

`Tab` shows the next scene, `Shift-Tab` the one before, a digit goes to that scene, and `q` or `Esc` quits.

A scene is a file in [`src/scenes`](src/scenes) that implements the trait in [`src/scene.rs`](src/scene.rs). To add one, copy the closest and list it in `all` in [`src/scenes.rs`](src/scenes.rs).
