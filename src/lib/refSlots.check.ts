// P016B P0-1 的纯函数检查。直接跑：
//   node src/lib/refSlots.check.ts
import {
  imageRefCount,
  maxImageRef,
  outOfRangeImageRef,
  refSlots,
} from "./refSlots.ts";

function check(name: string, got: unknown, want: unknown) {
  const g = JSON.stringify(got);
  const w = JSON.stringify(want);
  if (g !== w) throw new Error(`${name}: got ${g}, want ${w}`);
}

const refs = [
  { id: "text-1", isImage: false },
  { id: "asset:a", isImage: true },
  { id: "node-b", isImage: true },
];

check("文本节点不占槽位", [...refSlots(refs)], [["asset:a", 1], ["node-b", 2]]);
check("张数", imageRefCount(refs), 2);

// 删掉中间那张：后面的自动前移（这就是「删了重排」）
const afterRemove = [refs[0], refs[2]];
check("删中间重排", [...refSlots(afterRemove)], [["node-b", 1]]);

check("没写编号", maxImageRef("一只猫趴在窗台上"), 0);
check("图2", maxImageRef("参考图2的光线"), 2);
check("图 3 带空格", maxImageRef("把图 3 的衣服给图1"), 3);
check("繁体也认", maxImageRef("用圖2"), 2);
check("中文数字不算", maxImageRef("图二"), 0);

check("越界", outOfRangeImageRef("参考图3的光线", 2), 3);
check("没越界", outOfRangeImageRef("参考图2的光线", 2), 0);
check("没参考图时不提醒", outOfRangeImageRef("一张地图1的插图", 0), 0);

console.log("refSlots checks ok");
