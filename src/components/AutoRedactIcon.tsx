/** Six mosaic tiles with an automatic-action sparkle. Also drawn by the native capture toolbar. */
export function AutoRedactIcon({ size = 18 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
      <rect x="2" y="3" width="4" height="4" rx="1" />
      <rect x="2" y="10" width="4" height="4" rx="1" />
      <rect x="9" y="10" width="4" height="4" rx="1" />
      <rect x="2" y="17" width="4" height="4" rx="1" />
      <rect x="9" y="17" width="4" height="4" rx="1" />
      <rect x="16" y="17" width="4" height="4" rx="1" />
      <path d="m18 1 1.6 4.4L24 7l-4.4 1.6L18 13l-1.6-4.4L12 7l4.4-1.6Z" />
    </svg>
  );
}
