import { useMemo } from "react";
import { encodeQr } from "../utils/qr";

export default function QrCodeSvg({
  value,
  size = 188,
  label = "二维码",
}: {
  value: string;
  size?: number;
  label?: string;
}) {
  const qr = useMemo(() => (value ? encodeQr(value) : null), [value]);

  const path = useMemo(() => {
    if (!qr) return "";
    const parts: string[] = [];
    for (let r = 0; r < qr.size; r++) {
      for (let c = 0; c < qr.size; c++) {
        if (qr.modules[r][c]) {
          parts.push(`M${c},${r}h1v1h-1z`);
        }
      }
    }
    return parts.join("");
  }, [qr]);

  if (!qr) {
    return (
      <div className="qr-fallback-box" role="note">
        内容超过二维码承载上限，请直接复制下方链接或 YAML。
      </div>
    );
  }

  const quiet = 4;
  const viewSize = qr.size + quiet * 2;
  return (
    <div className="qr-code-frame">
      <svg
        width={size}
        height={size}
        viewBox={`${-quiet} ${-quiet} ${viewSize} ${viewSize}`}
        role="img"
        aria-label={label}
        shapeRendering="crispEdges"
      >
        <rect
          x={-quiet}
          y={-quiet}
          width={viewSize}
          height={viewSize}
          fill="#ffffff"
        />
        <path d={path} fill="#0e1117" />
      </svg>
    </div>
  );
}
