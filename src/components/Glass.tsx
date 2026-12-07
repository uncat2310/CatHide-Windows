/**
 * The editor's liquid glass is glisse's (Apple's Liquid Glass for the web): bars, the title and
 * the Dock over the picture are its `Glass`, shaped by their CSS border-radius; their controls
 * are glisse's too where it has one (Toolbar, Menu, SegmentedControl, Slider). Every other panel
 * is Acrylic, a plain element with the `acrylic` class (styles.css).
 */
export { Glass } from "glisse";

export function Divider() {
  return <span className="divider" aria-hidden="true" />;
}
