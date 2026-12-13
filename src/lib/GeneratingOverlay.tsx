// P016B P1-3：生成中的节点覆盖层。
//
// TapNow 是往节点里撒粒子星点；这里做的是低配但同目的的一版：
//   - 一条自上而下扫过的光带（扫描线）
//   - 几颗呼吸的星点
//   - 边框内发光呼吸
//
// 三条都只是「看一眼就知道它在生成」，不抢内容。全部 pointer-events: none，
// 不会挡住拖拽和右键；prefers-reduced-motion 时由 theme.css 关掉动画，只留静态光晕。
import type { CSSProperties } from "react";

/** 星点位置和节奏写死 —— 随机数会让每次渲染都跳，反而更吵。 */
const STARS: { left: string; top: string; size: number; delay: string }[] = [
  { left: "16%", top: "28%", size: 3, delay: "0s" },
  { left: "34%", top: "62%", size: 2, delay: "0.5s" },
  { left: "52%", top: "20%", size: 3.5, delay: "1.1s" },
  { left: "68%", top: "54%", size: 2, delay: "0.2s" },
  { left: "84%", top: "32%", size: 2.5, delay: "1.5s" },
  { left: "46%", top: "78%", size: 2, delay: "0.8s" },
];

export function GeneratingOverlay({ radius = 14 }: { radius?: number }) {
  return (
    <div
      aria-hidden="true"
      className="pointer-events-none absolute inset-0 overflow-hidden"
      style={{ borderRadius: radius }}
    >
      <span className="gen-glow absolute inset-0" style={{ borderRadius: radius }} />
      <span className="gen-scan-line" />
      {STARS.map((star) => {
        const style: CSSProperties = {
          left: star.left,
          top: star.top,
          width: star.size,
          height: star.size,
          animationDelay: star.delay,
        };
        return <span key={`${star.left}-${star.top}`} className="gen-star" style={style} />;
      })}
    </div>
  );
}
