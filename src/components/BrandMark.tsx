export default function BrandMark({ className }: { className?: string }) {
  return (
    <svg className={className} viewBox="0 0 1024 1024" fill="currentColor" aria-hidden="true" focusable="false">
      <path d="M240 240L484 784V496Z" />
      <path d="M240 240L484 784V496Z" transform="translate(1024 0) scale(-1 1)" />
    </svg>
  );
}
