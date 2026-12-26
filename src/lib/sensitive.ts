import type { ImageItem } from "./images";
import type { Effect, Granularity } from "./model";
import type { Stroke } from "./strokes";

// 自动识别: OCR words and QR codes / barcodes come from Windows (detect.rs, all on this computer);
// the rules below decide which of them are sensitive. Results are suggestions the user confirms.

export type Kind = "phone" | "email" | "id" | "card" | "otp" | "address" | "org" | "name" | "birth" | "plate" | "social" | "number" | "code";

export const KIND_TITLE: Record<Kind, string> = {
  phone: "电话",
  email: "邮箱",
  id: "证件号",
  card: "银行卡",
  otp: "验证码",
  address: "地址",
  name: "姓名",
  org: "单位",
  birth: "生日",
  plate: "车牌",
  social: "社交账号",
  number: "编号",
  code: "二维码",
};
export const KIND_ORDER: Kind[] = ["phone", "address", "org", "name", "email", "id", "birth", "card", "otp", "plate", "social", "number", "code"];

interface Rect {
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface Suggestion {
  id: number;
  kind: Kind;
  /** What was read there (shown as the box's tooltip); empty for codes. */
  text: string;
  /** Texture pixels of the unrotated image. */
  rect: Rect;
}

export interface Detection {
  lines: { words: { text: string; rect: Rect }[] }[];
  codes: { kind: "qr" | "barcode"; rect: Rect }[];
  language: string | null;
  enhanced_error: string | null;
}

export function suggestions(found: Detection): Suggestion[] {
  const rows = found.lines.map(parseLine);
  const codes = found.codes.map(k => ({ kind: "code" as const, text: k.kind === "qr" ? "二维码" : "条形码", rect: k.rect }));
  return dedupe([...rows.flatMap(matchText), ...matchCells(rows), ...codes]);
}

/** Only pass completed pages to the editor. A page that failed or was
 * cancelled must never be counted as checked, even if OCR returns late. */
export async function scanRemaining(
  pages: ImageItem[], selected: string, stopped: () => boolean,
  scan: (page: ImageItem, number: number) => Promise<{ list: Suggestion[]; warning: string | null }>,
  accept: (page: ImageItem, found: Suggestion[]) => void,
) {
  let warning: string | null = null;
  for (const [i, page] of pages.entries()) {
    if (page.id === selected) continue;
    if (stopped()) return "已停止识别";
    try {
      const result = await scan(page, i + 1);
      if (stopped()) return "已停止识别";
      if (result.warning) warning = "部分页面未启用增强识别，请核对";
      accept(page, result.list);
    } catch {
      return stopped() ? "已停止识别" : `第 ${i + 1} 页识别失败，已停止。请核对未处理的页面。`;
    }
  }
  return warning;
}

function cover(s: Suggestion) {
  // A recognizer often stops a few pixels short of the first/last glyph.
  const { x, y, w, h } = s.rect;
  const dx = s.kind === "code" ? 3 : Math.max(4, h * 0.38);
  const dy = s.kind === "code" ? 3 : Math.max(2, h * 0.18);
  return [Math.floor(x - dx), Math.floor(y - dy), Math.ceil(x + w + dx), Math.ceil(y + h + dy)];
}

/** Cover fractional OCR bounds outwards, including the same margin as the editor. */
export function quickBoxes(found: Detection) {
  return suggestions(found).map(cover);
}

/** Rectangle stroke covering a suggestion, with a little margin, in original pixels. */
export function suggestionStroke(s: Suggestion, item: ImageItem, effect: Effect, granularity: Granularity, group: number): Stroke {
  const k = item.width / item.texWidth;
  const ky = item.height / item.texHeight;
  const [left, top, right, bottom] = cover(s);
  const x0 = Math.max(0, Math.floor(left * k));
  const y0 = Math.max(0, Math.floor(top * ky));
  const x1 = Math.min(item.width, Math.ceil(right * k));
  const y1 = Math.min(item.height, Math.ceil(bottom * ky));
  return { tool: "rectangle", diameter: 0, points: [], rect: { x: x0, y: y0, w: x1 - x0, h: y1 - y0 }, effect, granularity, group };
}

// ---------------------------------------------------------------------------------------------
// Rules

interface Rule {
  kind: Kind;
  re: RegExp;
  /** Index of the capture group to cover (default: the whole match). */
  group?: number;
  /** Final say on a match (checksums, trimming); return null to drop it. */
  check?: (text: string) => string | null;
}

const CJK = "\\u3400-\\u9fff";
/** Not Chinese (or full-width punctuation): words of these get a space where the page shows a gap. */
const isLatin = (ch: string | undefined) => !!ch && !/[\u3000-\u303f\u3400-\u9fff\uff00-\uffef\s]/.test(ch);
const digits = (s: string) => s.replace(/\D/g, "");

function luhn(num: string) {
  let sum = 0;
  for (let i = 0; i < num.length; i++) {
    let d = +num[num.length - 1 - i];
    if (i % 2) d = d * 2 > 9 ? d * 2 - 9 : d * 2;
    sum += d;
  }
  return sum % 10 === 0;
}

const NAME_STOP = /(电话|手机|联系|地址|号码|微信|邮箱|身份|性别|年龄|出生|民族|籍贯|先生|女士).*$/;

/** Labels a name follows: 姓名：张三, 收件人 李四, 患者 王五… */
const NAME_LABELS =
  "收件人|收货人|寄件人|联系人|姓名|名字|户名|开户名|持卡人|签名|签字|经办人|负责人|法定代表人|法人代表|患者|病人|就诊人|监护人|家长|户主|被保险人|投保人|受益人|收款人|付款人|经手人|审核人|审批人|填表人|申请人|Name|Recipient";
// Common Chinese surnames (the large majority of people) and compound ones.
const SURNAMES =
  "王李张刘陈杨黄赵吴周徐孙马朱胡郭何高林罗郑梁谢宋唐许韩冯邓曹彭曾肖田董袁潘于蒋蔡余杜叶程苏魏吕丁任沈姚卢姜崔钟谭陆汪范金石廖贾夏韦付傅方白邹孟熊秦邱江尹薛闫阎段雷侯龙史陶黎贺顾毛郝龚邵万钱严覃武戴莫孔向汤常温康施文牛樊葛邢安齐易乔伍庞颜倪庄聂章鲁岳翟殷詹申欧耿关兰焦俞左柳甘祝包宁尚符舒阮柯纪梅童凌毕单季裴霍涂成苗谷盛曲翁冉骆蓝路游辛靳管柴蒙鲍华喻祁蒲房滕屈饶解牟艾尤阳时穆农司卓古吉缪简车项连芦麦褚娄窦戚岑景党宫费卜冷晏席卫米柏宗瞿桂全佟应臧闵苟邬边卞姬师和仇栾隋商刁沙荣巫寇桑郎甄丛仲虞敖巩明佘池查麻苑迟邝萧";
const COMPOUND = "欧阳|司马|诸葛|上官|慕容|令狐|皇甫|东方|尉迟|公孙|长孙|宇文|司徒|夏侯|澹台|端木|南宫|独孤";
/** A full Chinese name: surname + one or two characters. */
const CN_NAME = `(?:${COMPOUND})[${CJK}]{1,2}|[${SURNAMES}][${CJK}]{1,2}`;
/** Everyday words that happen to start with a surname character (headings, UI labels, chat). */
const NOT_NAMES = new Set(
  (
    "王者 张开 陈列 黄色 黄金 周末 周一 周二 周三 周四 周五 周六 周日 周年 周边 周期 高级 高中 高清 高速 何时 马上 马赛克 " +
    "谢谢 于是 许多 曾经 夏天 夏季 田园 任务 任何 方便 方法 方式 方案 方向 金额 白色 白天 万一 钱包 常用 常见 文件 文本 " +
    "文字 文章 文档 安全 安装 安排 齐全 时间 时候 明天 明日 明年 明白 明细 全部 全选 全文 全球 全国 全新 应用 应该 应急 " +
    "和平 和谐 车辆 车票 车主 路线 路过 路口 项目 连接 连续 简介 简单 简历 管理 管道 关于 关闭 关注 包括 包装 包含 包邮 " +
    "成功 成为 成都 单位 单号 季度 华为 华人 温度 康复 施工 严格 武汉 景点 景色 党员 党建 毕业 向前 向后 司机 古代 吉祥 " +
    "牛奶 宁波 江苏 江西 程序 程度 陆续 史上 毛巾 石头 龙头 雷达 卫生 卫星 米饭 尚未 解决 解释 解析 时尚 时长 游戏 游客 " +
    "申请 莫名 孔子 汤圆 罗马 罗列 叶子 林业 宋体 唐朝 韩国 范围 范例 金融 石油 易于 曲线 盛大 骆驼 蓝色 蒙古 房间 房子 " +
    "房东 房租 房屋 师傅 师生 商品 商家 商户 沙发 荣誉 池塘 查询 查看 查找 麻烦 迟到 宗教 冷静 费用 柏林 米兰 戴尔 黎明 " +
    "童年 童话 舒服 舒适 纪念 纪录 梅花 凌晨 单身 苗条 谷歌 艾特 尤其 阳光 阳台 时代 农业 卓越 古典 车站 项链 连衣裙 麦当劳"
  ).split(" "),
);
/** Words before the address itself: "我的地址是", "寄到", "住在". */
const ADDRESS_LEAD = /^.*?(?:(?:地址|住址)(?:是|为|在)?[:：]?|(?:寄|送|发|邮)(?:到|往|至)|住在)|^(?:到|往|至|在)/;

// Order matters: earlier rules claim their characters first.
const RULES: Rule[] = [
  { kind: "email", re: /[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)*\.[A-Za-z]{2,}/g },
  // China resident ID (18 digits with a date of birth inside).
  { kind: "id", re: /(?<!\d)\d{6}(?:19|20)\d{2}(?:0[1-9]|1[0-2])(?:0[1-9]|[12]\d|3[01])\d{3}[\dXx](?!\d)/g },
  // Singapore NRIC / FIN.
  { kind: "id", re: /(?<![A-Za-z0-9])[STFGM]\d{7}[A-Z](?![A-Za-z0-9])/gi },
  // Hong Kong ID A123456(7), Taiwan ID A123456789, Malaysian IC 900101-14-5678, US SSN, UK NI number.
  { kind: "id", re: /(?<![A-Za-z0-9])[A-Z]{1,2}\d{6}\s?[(（][0-9A][)）]/g },
  { kind: "id", re: /(?<![A-Za-z0-9])[A-Z][12]\d{8}(?![A-Za-z0-9])/g },
  { kind: "id", re: /(?<![\d-])\d{6}-\d{2}-\d{4}(?![\d-])/g },
  { kind: "id", re: /(?<![\d-])\d{3}-\d{2}-\d{4}(?![\d-])/g },
  { kind: "id", re: /\b[A-CEGHJ-PR-TW-Z]{2} ?\d{2} ?\d{2} ?\d{2} ?[A-D]\b/g },
  // Chinese passports (E / EA / G + digits) and anything after a passport / permit / ID label.
  { kind: "id", re: /(?<![A-Za-z0-9])(?:E[A-Z]?\d{7,8}|G\d{8})(?![A-Za-z0-9])/g },
  {
    kind: "id",
    re: /(?:护照(?:号码|号)?|通行证(?:号码|号)?|证件号(?:码)?|身份证(?:号码|号)?|Passport(?: No\.?| Number)?|NRIC(?: No\.?)?|FIN(?: No\.?)?|IC(?: No\.?)|ID(?: No\.?| Number))\s*[:：#]?\s*([A-Z0-9][A-Z0-9 ()-]{4,}[A-Z0-9)])/gi,
    group: 1,
  },
  { kind: "card", re: /(?<!\d)\d(?:[ -]?\d){12,18}(?!\d)/g, check: (t) => (luhn(digits(t)) ? t : null) },
  // Card security code and expiry after their labels.
  { kind: "otp", re: /(?:(?:短信|登录|动态)?验证码|动态口令|校验码|(?<![A-Za-z])(?:OTP|verification\s+code|one[- ]time\s+(?:code|passcode))(?:\s+is)?)\s*[:：]?\s*(\d{4,8})(?!\d)/gi, group: 1 },
  { kind: "otp", re: /^\s*Code\s*[:：]?\s*(\d{6})\s*$/gi, group: 1 },
  { kind: "card", re: /(?:CVV2?|CVC|安全码|验证码)\s*[:：]?\s*(\d{3,4})(?!\d)/gi, group: 1 },
  { kind: "card", re: /(?:Exp(?:iry|\.)?(?: Date)?|Valid (?:Thru|Until)|有效期(?:至)?)\s*[:：]?\s*(\d{2}\s*\/\s*\d{2,4})/gi, group: 1 },
  // Date of birth after its label.
  {
    kind: "birth",
    re: /(?:出生(?:日期|年月)?|生日|Date of Birth|DOB|D\.O\.B\.?|Birth ?(?:day|date))\s*[:：]?\s*(\d{4}\s*[年./-]\s*\d{1,2}\s*[月./-]\s*\d{1,2}\s*日?|\d{1,2}[./ -]\d{1,2}[./ -]\d{2,4}|\d{1,2} [A-Z][a-z]{2,8},? \d{4}|[A-Z][a-z]{2,8} \d{1,2},? \d{4})/gi,
    group: 1,
  },
  // Licence plates: 粤B·D12345 / 京A12345, Singapore SBA 1234 A, or anything after a plate label.
  { kind: "plate", re: /[京津沪渝冀豫云辽黑湘皖鲁新苏浙赣鄂桂甘晋蒙陕吉闽贵粤青藏川宁琼][A-Z][·• ]?[A-Z0-9]{5,6}(?![A-Za-z0-9])/g },
  { kind: "plate", re: /\bS[A-HJ-NP-Z]{1,2} ?\d{2,4} ?[A-HJ-NP-Z]\b/g },
  { kind: "plate", re: /(?:车牌(?:号码|号)?|Vehicle(?: No\.?| Number)?|Plate(?: No\.?| Number)?)\s*[:：]?\s*([A-Z0-9\u4e00-\u9fff][A-Z0-9·• -]{4,9}[A-Z0-9])/gi, group: 1 },
  // Chat / social accounts after their labels, and raw WeChat ids.
  {
    kind: "social",
    re: /(?:微信号?|WeChat(?: ID)?|QQ号?|抖音号|小红书号|微博|Telegram|Line(?: ID)?|Instagram|IG|Facebook|Twitter|X|TikTok)\s*[:：]\s*(@?[A-Za-z0-9][A-Za-z0-9_.-]{3,30})/gi,
    group: 1,
  },
  { kind: "social", re: /\bwxid_[A-Za-z0-9]{6,}/g },
  // Phone numbers, but not a piece of a longer spaced-out number ("6222 0212 3456…").
  { kind: "phone", re: /(?<![\d+][ -]?)(?:\+?86[ -]?)?1[3-9]\d(?:[ -]?\d){8}(?![ -]?\d)/g },
  { kind: "phone", re: /(?<![\d+][ -]?)(?:\+?65[ -]?)?[3689]\d{3}[ -]?\d{4}(?![ -]?\d)/g },
  { kind: "phone", re: /\+\d{1,3}[ -]?\d(?:[ -]?\d){6,13}(?!\d)/g },
  { kind: "phone", re: /(?<!\d)0\d{2,3}-\d{7,8}(?!\d)/g },
  // After a label: 收件人 张三 / Name: Tan Ah Kow. Words that also appear in running text
  // (甲方, 房东…) count only when a colon follows (OCR sometimes reads it as 。).
  ...[
    `(?:${NAME_LABELS})[)）]?\\s*[:：。]?`,
    "(?:出租人|承租人|房东|租客|业主|甲方|乙方|客户|借款人|担保人|老师|学生|员工|医生|Tenant|Landlord|Student|Patient|Full Name|Customer|Applicant|Cardholder|Account Holder|Contact|Attn|Attention|From|To|Signed)[)）]?\\s*[:：。]",
  ].map(
    (label): Rule => ({
      kind: "name",
      re: new RegExp(`${label}\\s*([${CJK}·]{2,8}|[A-Z][A-Za-z'.-]+(?: [A-Z][A-Za-z'.-]+){0,3})`, "g"),
      group: 1,
      check: (t) => {
        const v = t.replace(NAME_STOP, "");
        return v.length >= 2 ? v.slice(0, /[A-Za-z]/.test(v) ? undefined : 4) : null;
      },
    }),
  ),
  // Family members in forms: 父亲 张建国 / 母亲 李秀英 (no colon needed).
  {
    kind: "name",
    re: new RegExp(`(?:父亲|母亲|继父|继母|养父|养母|配偶|丈夫|妻子|爱人|儿子|女儿|哥哥|姐姐|弟弟|妹妹|祖父|祖母|外祖父|外祖母|爷爷|奶奶|外公|外婆|岳父|岳母|公公|婆婆)[:：]?\\s*(${CN_NAME})`, "g"),
    group: 1,
    check: (t) => (NOT_NAMES.has(t) ? null : t.replace(NAME_STOP, "") || null),
  },
  // Résumés list a referee after the school: …中学 毕业 王老五.
  { kind: "name", re: new RegExp(`(?:毕业|肄业|结业|毕)[.。，,、\\s]*(${CN_NAME})`, "g"), group: 1, check: (t) => (NOT_NAMES.has(t) ? null : t) },
  // An 8-digit date right after a name is a date of birth: 张建国 19700101.
  { kind: "birth", re: new RegExp(`(?:${CN_NAME})[:：]?\\s*((?:19|20)\\d{2}(?:0[1-9]|1[0-2])(?:0[1-9]|[12]\\d|3[01]))(?!\\d)`, "g"), group: 1 },
  // 王先生 / 李老师 / 张总: surname + honorific, masked together.
  { kind: "name", re: new RegExp(`(?:${COMPOUND}|[${SURNAMES}])[${CJK}]?(?:先生|女士|小姐|老师|同学|经理|医生|律师|主任|阿姨|叔叔|老板|师傅)`, "g") },
  // 我是张三 / 我叫李四 / 本人王五 / 签名：赵六, and @张三 mentions.
  { kind: "name", re: new RegExp(`(?:我是|我叫|本人|签名[:：]?|签字[:：]?)(${CN_NAME})`, "g"), group: 1, check: (t) => (NOT_NAMES.has(t) ? null : t.replace(NAME_STOP, "") || null) },
  { kind: "name", re: new RegExp(`@(${CN_NAME}|[A-Za-z][\\w.-]{1,24})`, "g"), group: 1 },
  // Mr Tan / Mdm Lim Siew Hua / Dr. Wong / Dear John Smith.
  { kind: "name", re: /\b(?:Mr|Mrs|Ms|Miss|Mdm|Madam|Dr|Prof)\.?\s+[A-Z][a-z]+(?:\s+[A-Z][a-z]+){0,2}/g },
  { kind: "name", re: /\b(?:Dear|Hi|Hello)\s+([A-Z][a-z]+\s+[A-Z][a-z]+(?:\s+[A-Z][a-z]+)?)/g, group: 1 },
  // A line that is nothing but a Chinese name (form cells, signatures, chat senders): 林小满.
  { kind: "name", re: new RegExp(`^\\s*(${CN_NAME})\\s*$`, "g"), group: 1, check: (t) => (NOT_NAMES.has(t) ? null : t) },
  // A short Chinese name right before a mobile number, as on parcel labels: 林小满 13912345678.
  { kind: "name", re: new RegExp(`(?<![${CJK}])([${CJK}]{2,3})\\s*(?=(?:\\+?86)?1[3-9]\\d{9}(?!\\d))`, "g"), group: 1, check: (t) => t.replace(NAME_STOP, "") || null },
  // Chinese addresses: …省/市/区/县 … 路/街/号/幢/室…
  {
    kind: "address",
    re: new RegExp(
      `[${CJK}]{2,}(?:省|自治区|市|区|县|镇)[${CJK}A-Za-z0-9 #\\-—()（）]*?(?:路|街|道|巷|弄|村|号|栋|幢|楼|室|单元|大厦|小区|花园|广场|公寓)[${CJK}A-Za-z0-9#\\-—()（）]*`,
      "g",
    ),
    check: (t) => t.replace(ADDRESS_LEAD, "") || null,
  },
  // Schools, employers and other places tied to a person: 浙江省示例县示例镇中学, 示例大学.
  {
    kind: "org",
    re: new RegExp(`[${CJK}]{2,24}?(?:省|市|县|区|镇|乡)[${CJK}]{0,32}?(?:中心小学|小学|中学|学校|大学|学院|幼儿园|医院|卫生院|公司|集团|工厂|银行|政府|委员会|派出所|事务所)`, "g"),
    check: (t) => t.replace(ADDRESS_LEAD, "").replace(/^(?:中共党员|共青团员|党员|团员|群众)/, "") || null,
  },
  { kind: "org", re: new RegExp(`(?<![${CJK}])[${CJK}]{2,6}(?:大学|学院|中学|小学)(?![${CJK}]{0,2}(?:毕业|考试|招生|教育|课程))`, "g"), check: (t) => (/^(?:这所|那所|一所|本|该|我们|你们|他们)/.test(t) ? null : t) },
  // Province / city / county / town chains without a street: 浙江省杭州市示例区示例镇.
  { kind: "address", re: new RegExp(`[${CJK}]{2,3}(?:省|市)[${CJK}]{1,6}?(?:市|县|区)(?:[${CJK}]{1,6}?(?:镇|乡|街道))?`, "g"), check: (t) => t.replace(ADDRESS_LEAD, "").replace(/^(?:中共党员|共青团员|党员|团员|群众)/, "") || null },
  // Street and building without the city: 示例路188号…, 7栋2单元1203室.
  { kind: "address", re: new RegExp(`[${CJK}]{2,}(?:路|街|大道|大街|巷|弄|胡同)\\d+(?:号|弄)[${CJK}A-Za-z0-9#\\-]*`, "g"), check: (t) => t.replace(ADDRESS_LEAD, "") || null },
  { kind: "address", re: /\d+(?:栋|幢|座|号楼)(?:\d+单元)?\d+(?:室|号|层)?/g },
  // Singapore: Blk 123 …, 12 Orchard Road, #12-34, Singapore 123456.
  { kind: "address", re: /\b(?:Blk|Block)\s*\d+[A-Z]?\b.*$/gi },
  {
    kind: "address",
    re: /\b\d{1,4}[A-Z]?\s+(?:[A-Z][a-z]+\s+){1,4}(?:Road|Rd|Street|St|Avenue|Ave|Drive|Dr|Crescent|Cres|Lane|Ln|Way|Walk|Close|Place|Pl|Link|Central|Rise|View|Park|Boulevard)\b.*$/g,
  },
  { kind: "address", re: /#\d{1,3}-\d{1,5}[A-Z]?/g },
  { kind: "address", re: /\b(?:Unit|Apt|Apartment|Suite|Flat)\s*#?\s*[A-Z0-9-]{1,8}\b/g },
  // US / UK style: "Springfield, IL 62704", "London SW1A 1AA".
  { kind: "address", re: /\b[A-Z][a-z]+(?: [A-Z][a-z]+)?,? [A-Z]{2} \d{5}(?:-\d{4})?\b/g },
  { kind: "address", re: /\b[A-Z]{1,2}\d[A-Z\d]? \d[A-Z]{2}\b/g },
  { kind: "address", re: /\b(?:Singapore|S)\s?\(?\d{6}\)?(?!\d)/g },
  // After a label: 地址：… (rest of the line).
  { kind: "address", re: /(?:收货地址|收件地址|寄件地址|详细地址|家庭住址|通讯地址|户籍地址|地址|住址|Address|Home Address|Mailing Address)\s*[:：]\s*(.{4,})$/gi, group: 1 },
  // Order / tracking / account numbers.
  {
    kind: "number",
    re: /(?:订单号|订单编号|单号|运单号|快递单号|账号|帐号|账户|会员号|会员卡号|卡号|学号|工号|员工号|员工编号|社保卡号|社保号|医保卡号|病历号|住院号|门诊号|保单号|合同编号|发票号码|税号|纳税人识别号|统一社会信用代码|车架号|VIN|Order(?: No\.?| ID)?|Tracking(?: No\.?| Number)?|Account(?: No\.?| Number)?|Policy(?: No\.?)?|Member(?:ship)? (?:No\.?|ID)|Employee ID|Staff ID|Student ID|Customer ID|User ID|Invoice No\.?|Ref(?:erence)?(?: No\.?)?)\s*[:：#]?\s*([A-Za-z0-9][A-Za-z0-9 -]{3,}[A-Za-z0-9])/gi,
    group: 1,
  },
  // IPv4 addresses.
  { kind: "number", re: /(?<![\d.])(?:(?:25[0-5]|2[0-4]\d|1?\d?\d)\.){3}(?:25[0-5]|2[0-4]\d|1?\d?\d)(?![\d.])/g },
  {
    kind: "number",
    re: /(?<![A-Za-z0-9])[A-Za-z]{0,4}\d(?:[ -]?\d){9,}[A-Za-z]{0,2}(?![A-Za-z0-9])/g,
    // Not dates: 2026-11-28, or periods like 200609-201208 in a résumé.
    check: (t) => (/^(?:19|20)\d{2}[-/.]\d{1,2}[-/.]\d{1,2}/.test(t) || /^(?:19|20)\d{3,6}\s*-\s*(?:19|20)\d{3,6}$/.test(t) ? null : t),
  },
];

interface Glyph {
  rect: Rect;
}

/** One OCR line → its text, with a box for every character (spaces only between Latin words). */
function lineText(words: Detection["lines"][number]["words"]) {
  let text = "";
  const glyphs: (Glyph | null)[] = [];
  words.forEach((w, i) => {
    const chars = Array.from(w.text);
    // A space only where the page shows one: Windows OCR also splits inside words and numbers
    // ("1 39 1234 5678", "demo1 1@example.com", "+ 65"). Keep digit fragments together,
    // but don't let a touching Latin label swallow the first of two phone cells.
    const prev = text[text.length - 1];
    const before = words[i - 1];
    const gap = before ? w.rect.x - (before.rect.x + before.rect.w) : 0;
    const spaced = before && gap > 0.22 * Math.max(w.rect.h, before.rect.h);
    const next = words[i + 1];
    const mobile = /^1[3-9]\d{9}$/;
    const phones = before && mobile.test(w.text) && (
      (spaced && mobile.test(before.text)) ||
      (/[a-z]$/i.test(before.text) && next && mobile.test(next.text) && next.rect.x - w.rect.x - w.rect.w > w.rect.h * 0.22)
    );
    if (phones || (spaced && isLatin(prev) && isLatin(chars[0]) && !(/\d/.test(prev) && /\d/.test(chars[0])))) {
      text += " ";
      glyphs.push(null);
    }
    // Windows OCR boxes whole words; split them evenly between the characters.
    chars.forEach((ch, j) => {
      text += ch;
      for (let u = 1; u < ch.length; u++) glyphs.push(null); // surrogate pairs take two slots
      glyphs.push({ rect: { x: w.rect.x + (w.rect.w * j) / chars.length, y: w.rect.y, w: w.rect.w / chars.length, h: w.rect.h } });
    });
  });
  return { text, glyphs };
}

function union(glyphs: (Glyph | null)[], from: number, to: number): Rect | null {
  let x0 = Infinity, y0 = Infinity, x1 = -Infinity, y1 = -Infinity;
  for (let i = from; i < to; i++) {
    const g = glyphs[i];
    if (!g) continue;
    x0 = Math.min(x0, g.rect.x);
    y0 = Math.min(y0, g.rect.y);
    x1 = Math.max(x1, g.rect.x + g.rect.w);
    y1 = Math.max(y1, g.rect.y + g.rect.h);
  }
  return x1 > x0 ? { x: x0, y: y0, w: x1 - x0, h: y1 - y0 } : null;
}

type Found = Omit<Suggestion, "id">;

type Line = Detection["lines"][number];
const parseLine = ({ words }: Line, index: number) => ({
  ...lineText(words), index, r: union(words, 0, words.length) ?? { x: 0, y: 0, w: 0, h: 0 },
});

export function matchLine(line: Line): Found[] {
  return matchText(lineText(line.words));
}

function matchText({ text, glyphs }: ReturnType<typeof lineText>): Found[] {
  const taken = new Array(text.length).fill(false);
  const out: Found[] = [];
  for (const rule of RULES) {
    rule.re.lastIndex = 0;
    // The rule set is large. Avoid a RegExp clone for every rule on every line.
    let m: RegExpExecArray | null;
    while ((m = rule.re.exec(text)) !== null) {
      if (!m[0] || !rule.re.global) break;
      let part = rule.group ? m[rule.group] : m[0];
      if (!part) continue;
      let start = m.index! + (rule.group ? m[0].indexOf(part) : 0);
      if (rule.check) {
        const kept = rule.check(part.trim());
        if (!kept) continue;
        const offset = part.indexOf(kept);
        if (offset < 0) continue;
        start += offset;
        part = kept;
      }
      const end = start + part.length;
      if (taken.slice(start, end).some(Boolean)) continue;
      const rect = union(glyphs, start, end);
      if (!rect) continue;
      taken.fill(true, start, end);
      if (rule.kind === "number" && !rule.group && part.length >= 23 && /^1[3-9]\d{9}(?: 1[3-9]\d{9})+$/.test(part)) {
        const phones = part.split(" ").flatMap((text, i) => {
          const pos = start + i * 12;
          const rect = union(glyphs, pos, pos + 11);
          return rect ? [{ kind: "phone" as const, text, rect }] : [];
        });
        if (phones.length === (part.length + 1) / 12) {
          out.push(...phones);
          continue;
        }
      }
      out.push({ kind: rule.kind, text: part.trim(), rect });
    }
  }
  return out;
}

/** Only neighbouring bands can overlap. Recheck exact geometry on every candidate. */
function rowIndex<T>(values: T[], height: (v: T) => number, scale = 1) {
  const span = Math.max(2, scale * values.reduce((max, v) => Math.max(max, height(v)), 0));
  const bands = new Map<number, T[]>();
  return {
    add(y: number, value: T) {
      const key = Math.floor(y / span);
      const data = bands.get(key);
      if (data) data.push(value);
      else bands.set(key, [value]);
    },
    near(y: number) {
      const key = Math.floor(y / span);
      return (bands.get(key) ?? []).concat(bands.get(key - 1) ?? [], bands.get(key + 1) ?? []);
    },
  };
}

const LONE_LABEL = new RegExp(`^(?:${NAME_LABELS})[:：]?$`);
const VALUE_NAME = new RegExp(`^[:：]?\\s*(${CN_NAME}|[A-Z][a-z]+(?: [A-Z][a-z]+){1,3})`);

/**
 * Forms and tables put the label and the name in separate cells, which OCR reads as separate
 * lines: "姓名" with the name to its right on the same row, or a 姓名 column header with names
 * below it.
 */
export function matchAcrossLines(lines: Line[]): Found[] {
  return matchCells(lines.map(parseLine));
}

function matchCells(boxes: ReturnType<typeof parseLine>[]): Found[] {
  const labels = boxes.filter(b => b.r.h > 0 && LONE_LABEL.test(b.text.replace(/\s+/g, "")));
  if (!labels.length) return [];
  const rows = rowIndex(boxes, b => b.r.h, 4);
  for (const b of boxes) if (b.r.h > 0) rows.add(b.r.y, b);
  const out: Found[] = [];
  /** The name a cell starts with, if any. */
  const take = (b: (typeof boxes)[number]) => {
    const m = b.text.match(VALUE_NAME);
    if (!m) return false;
    let name = m[1];
    if (!/[A-Za-z]/.test(name)) name = name.replace(NAME_STOP, "").slice(0, 4);
    if (name.length < 2 || NOT_NAMES.has(name)) return false;
    const from = b.text.indexOf(name);
    const r = union(b.glyphs, from, from + name.length);
    if (r) out.push({ kind: "name", text: name, rect: r });
    return !!r;
  };
  for (const label of labels) {
    const h = label.r.h;
    const cy = label.r.y + h / 2;
    // The cell to the right on the same row.
    const right = rows.near(cy)
      .filter((b) => b !== label && b.r.x > label.r.x + label.r.w - 2 && Math.abs(b.r.y + b.r.h / 2 - cy) < h * 0.6)
      .sort((a, b) => a.r.x - b.r.x || a.index - b.index)[0];
    if (right && right.r.x - (label.r.x + label.r.w) < h * 12 && take(right)) continue;
    // A column header: names below it, one per row, until the column ends.
    let y = label.r.y + h;
    for (let row = 0; row < 40; row++) {
      const below = rows.near(y)
        .filter((b) => b.r.y >= y - 2 && b.r.y - y < h * 3 && b.r.x < label.r.x + label.r.w + h && b.r.x + b.r.w > label.r.x - h)
        .sort((a, b) => a.r.y - b.r.y || a.index - b.index)[0];
      if (!below) break;
      take(below);
      y = below.r.y + below.r.h;
    }
  }
  return out;
}

/** Drop repeats (overlapping OCR tiles) and boxes inside a bigger one. */
function dedupe(list: Found[]): Suggestion[] {
  const area = (r: Rect) => r.w * r.h;
  const sorted = list.sort((a, b) => area(b.rect) - area(a.rect));
  const kept: Found[] = [];
  const rows = sorted.length > 32 ? rowIndex(sorted, s => s.rect.h) : null;
  for (const s of sorted) {
    const inside = (rows?.near(s.rect.y) ?? kept).some((k) => {
      const ix = Math.max(0, Math.min(k.rect.x + k.rect.w, s.rect.x + s.rect.w) - Math.max(k.rect.x, s.rect.x));
      const iy = Math.max(0, Math.min(k.rect.y + k.rect.h, s.rect.y + s.rect.h) - Math.max(k.rect.y, s.rect.y));
      return ix * iy > 0.6 * area(s.rect);
    });
    if (!inside) {
      rows?.add(s.rect.y, s);
      kept.push(s);
    }
  }
  // Reading order: top to bottom, then left to right.
  kept.sort((a, b) => (Math.abs(a.rect.y - b.rect.y) > Math.min(a.rect.h, b.rect.h) / 2 ? a.rect.y - b.rect.y : a.rect.x - b.rect.x));
  return kept.map((s, id) => ({ ...s, id }));
}
