export default function BrandMark({ className }: { className?: string }) {
  return (
    <svg
      className={className}
      viewBox="0 0 36 36"
      fill="none"
      aria-hidden="true"
    >
      <defs>
        <mask id="brand-exit-arrow" maskUnits="userSpaceOnUse" x="0" y="0" width="36" height="36">
          <rect width="36" height="36" fill="white" />
          <path
            d="M12.4 13H22.9M19.1 8.9 22.9 13l-3.8 4.1"
            fill="none"
            stroke="black"
            strokeWidth="2.5"
            strokeLinecap="round"
            strokeLinejoin="round"
          />
        </mask>
      </defs>
      <path
        d="M18 33.2C18 33.2 6.3 20.5 6.3 12.3C6.3 6.2 11.5 1.8 18 1.8C24.5 1.8 29.7 6.2 29.7 12.3C29.7 20.5 18 33.2 18 33.2Z"
        fill="currentColor"
        mask="url(#brand-exit-arrow)"
      />
    </svg>
  );
}
