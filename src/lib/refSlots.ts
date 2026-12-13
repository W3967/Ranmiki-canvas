// P016B P0-1：参考图槽位。
//
// 「图1 / 图2」能不能当指代用，取决于**全链路是不是同一个顺序**：
//   chip 上的编号 = 提示词里写的编号 = 后端 collect_ref_images 的收集顺序。
//
// 只有**真能出图的引用**才占槽位：画布上的图片节点、资产库里的图。
// 文本节点、任务卡这类只是「@引用」，不占位 —— 否则用户写「图2」会错位一张，
// 生成结果和预期对不上，比没有编号更糟。
//
// 删除某张后编号自动重排，就是这里「按当前数组重新数一遍」带来的。

export interface RefLike {
  id: string;
  /** 这张引用能不能作为图像参考图提交给生图通道 */
  isImage: boolean;
}

/** 按出现顺序给能出图的引用编号：1、2、3…（即图1、图2、图3）。 */
export function refSlots(refs: readonly RefLike[]): Map<string, number> {
  const slots = new Map<string, number>();
  let slot = 0;
  for (const ref of refs) {
    if (!ref.isImage) continue;
    slot += 1;
    slots.set(ref.id, slot);
  }
  return slots;
}

/** 能出图的引用张数（= 最大编号）。 */
export function imageRefCount(refs: readonly RefLike[]): number {
  return refs.reduce((n, ref) => (ref.isImage ? n + 1 : n), 0);
}

/** 提示词里「图3」这类编号引用的最大值；没写就是 0。 */
export function maxImageRef(text: string): number {
  let max = 0;
  for (const match of text.matchAll(/[图圖]\s*([0-9]+)/g)) {
    const n = Number(match[1]);
    if (Number.isFinite(n) && n > max) max = n;
  }
  return max;
}

/**
 * 提示词写到了不存在的编号时，返回那个最大编号（0 = 没问题）。
 *
 * 只用来提醒，不拦发送：用户可能只是在写「图10个」这种正常句子，
 * 也可能真想让模型自己发挥，硬拦反而碍事。
 * 一张参考图都没有时不提醒 —— 那多半是在写「地图1」这类普通词。
 */
export function outOfRangeImageRef(text: string, count: number): number {
  if (count <= 0) return 0;
  const max = maxImageRef(text);
  return max > count ? max : 0;
}
