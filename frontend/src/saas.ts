import { api, qs, type Row } from './api';

export interface Rights {
  repo_limit: number;
  member_limit: number;
  allow_byok: boolean;
  billing_mode: 'fixed' | 'metered';
}
export interface Plan extends Rights {
  audience: 'personal' | 'enterprise';
  id: string;
  name: string;
  description: string;
  price_fen: number;
  days: number;
  enabled: boolean;
  version: number;
}
export interface Company extends Rights {
  space_id: string;
  space_name: string;
  company_name: string;
  contact?: string;
  status: string;
  reason?: string;
  plan_active?: boolean;
  plan_id?: string;
  plan_name?: string;
  expires_at?: string;
  balance_fen?: number;
  version: number;
  repo_count: number;
  member_count: number;
  managed: boolean;
  entitled: boolean;
  saas_enabled: boolean;
}
export interface PlatformModel {
  id: string;
  name: string;
  model: string;
  unit_price_fen: number;
  allow_private: boolean;
  is_default: boolean;
}
export type Catalog = Pick<Company, 'managed' | 'entitled' | 'allow_byok'> & {
  billing_mode: Rights['billing_mode'] | null;
  items: PlatformModel[];
  total: number;
};
export const companyStatus: Record<string, string> = {
  draft: '未申请',
  pending: '待审核',
  rejected: '已驳回',
  active: '已入驻',
  suspended: '已暂停',
};
export const orderStatus: Record<string, string> = {
  pending: '待支付',
  paid: '已支付',
  closed: '已关闭',
  review: '待人工核对',
};
export const fees = (mode: string) => (mode === 'metered' ? '按量计费' : '套餐内含');

export function yuan(fen?: number) {
  if (fen == null || !Number.isSafeInteger(fen)) return '—';
  const digits = String(Math.abs(fen)).padStart(3, '0');
  return (fen < 0 ? '-' : '') + digits.slice(0, -2) + '.' + digits.slice(-2);
}
export function money(fen?: number) {
  const amount = yuan(fen);
  return amount === '—' ? amount : '¥' + amount;
}
export function parseFen(value: string) {
  const match = /^(0|[1-9][0-9]{0,6})(?:\.([0-9]{1,2}))?$/.exec(value);
  if (!match || match[0] !== value) throw new Error('请按元填写金额，最多两位小数。');
  const amount = Number(match[1] + (match[2] || '').padEnd(2, '0'));
  if (amount < 1 || amount > 100000000) throw new Error('金额须在 0.01 至 1000000.00 元之间。');
  return amount;
}

export function checkoutUrl(value: string, sandbox: boolean) {
  const gateway = sandbox
    ? 'https://openapi-sandbox.dl.alipaydev.com/gateway.do'
    : 'https://openapi.alipay.com/gateway.do';
  if (typeof value === 'string' && value.startsWith(gateway + '?') && !/[#\s\\]/.test(value)) {
    const url = new URL(value);
    const methods = url.searchParams.getAll('method');
    if (methods.length === 1 && methods[0] === 'alipay.trade.page.pay' && url.searchParams.get('sign'))
      return url.href;
  }
  throw new Error('未能核实支付宝收银台地址，请先核对订单。');
}
export const audienceOf = (c: Company) => (c.status === 'personal' ? 'personal' : 'enterprise');
export const subscribed = (c: Company) => (c.status === 'personal' ? !!c.plan_active : c.entitled);
export function renewable(c: Company, p: Plan) {
  if (p.audience !== audienceOf(c)) return false;
  if (p.audience === 'personal') return !subscribed(c) || c.plan_id === p.id;
  return (
    !c.entitled ||
    (c.plan_id === p.id &&
      c.repo_limit === p.repo_limit &&
      c.member_limit === p.member_limit &&
      c.billing_mode === p.billing_mode &&
      c.allow_byok === p.allow_byok)
  );
}
export async function catalog(sid: string) {
  const path = '/companies/' + sid + '/platform-models';
  const get = (page: number) => api<Catalog>(path + qs({ page, page_size: 50 }));
  const result = await get(1);
  for (let page = 2; result.items.length < result.total; page++) {
    const next = await get(page);
    if (!next.items.length) break;
    result.items.push(...next.items);
  }
  return result;
}
export const byok = (c: Catalog) => !c.managed || (c.entitled && c.allow_byok);
export function modelFee(c: Catalog, model: PlatformModel) {
  if (!c.managed) return '自托管';
  if (!c.entitled || !c.billing_mode) return '暂无有效权益';
  return c.billing_mode === 'metered' ? money(model.unit_price_fen) + ' / 评审项' : '套餐内含';
}
export const reportOnly = (kind: string) => ['security', 'dependency', 'license'].includes(kind);
export function selection(c: Catalog, models: Row[], draft: Row) {
  if (reportOnly(draft.kind))
    return draft.model_id || draft.platform_model_id
      ? { error: '此类型仅读取报告，请将模型版本改为「不调用模型」。' }
      : { description: '仅读取报告，不调用模型' };
  if (c.managed && !c.entitled) return { error: '当前空间无有效权益，暂不能调用模型。' };
  if (draft.model_id) {
    if (!byok(c)) return { error: '当前权益不含自带模型，请改选平台模型。' };
    const own = models.find((m) => m.id === draft.model_id && m.active);
    if (!own) return { error: '此模型版本已停用或不可见，请重新选择。' };
    return {
      description:
        own.name + ' · v' + own.version + (c.managed ? ' · 由模型服务商收费，平台不扣费' : ' · 自托管'),
      private: own.config?.allow_private,
    };
  }
  if (!c.managed && !draft.platform_model_id) return { description: '使用部署默认模型' };
  const model = c.items.find((m) =>
    draft.platform_model_id ? m.id === draft.platform_model_id : m.is_default,
  );
  if (!model)
    return {
      error: draft.platform_model_id
        ? '所选平台模型已不可用，请重新选择。'
        : '暂无默认平台模型，请选择可用模型。',
    };
  return {
    description: model.name + ' · ' + model.model + ' · ' + modelFee(c, model),
    private: model.allow_private,
  };
}
