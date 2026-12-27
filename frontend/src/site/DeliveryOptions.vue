<script setup lang="ts">
import { computed, ref } from 'vue';
import { ArrowRight, Check, Copy } from '@lucide/vue';
import { useStore } from '../store';
import { deliveries, detailSpecs, type DetailKey } from './catalog';
const s = useStore();
const detailOpen = ref(false);
const activeDetailKey = ref<DetailKey>('demo');
const copied = ref(false);
const currentDetail = computed(() => detailSpecs[activeDetailKey.value]);
function openDetail(key: DetailKey) {
  activeDetailKey.value = key;
  copied.value = false;
  detailOpen.value = true;
}

async function copyDetailCode() {
  const text = currentDetail.value.code;
  if (!text) return;
  try {
    await navigator.clipboard.writeText(text);
    copied.value = true;
    window.setTimeout(() => {
      copied.value = false;
    }, 2000);
  } catch {
    copied.value = false;
  }
}
</script>
<template>
  <div class="delivery">
    <el-button v-for="item in deliveries" :key="item.key" @click="openDetail(item.key)">
      <component :is="item.icon" /><strong>{{ item.title }}</strong
      ><span>{{ item.desc }}</span>
      <b>{{ item.action }}<ArrowRight /></b>
    </el-button>
  </div>
  <el-dialog v-model="detailOpen" :title="currentDetail.title" width="min(600px, 92vw)">
    <div class="detail-dialog">
      <p class="detail-kicker">{{ currentDetail.kicker }}</p>
      <p class="detail-summary">{{ currentDetail.summary }}</p>

      <dl class="detail-specs">
        <template v-for="sp in currentDetail.specs" :key="sp.label">
          <dt>{{ sp.label }}</dt>
          <dd>{{ sp.value }}</dd>
        </template>
      </dl>

      <div v-if="currentDetail.code" class="detail-code-wrap">
        <div class="detail-code-bar">
          <span class="mono">Shell</span>
          <el-button native-type="button" class="link" @click="copyDetailCode" link type="primary">
            <Check v-if="copied" />
            <Copy v-else />
            {{ copied ? '已复制' : '复制命令' }}
          </el-button>
        </div>
        <pre><code>{{ currentDetail.code }}</code></pre>
      </div>

      <div class="detail-actions">
        <el-button native-type="button" @click="detailOpen = false">关闭</el-button>
        <el-button
          type="primary"
          :to="
            s.user?.is_admin
              ? s.landing
              : !s.user
                ? '/login'
                : currentDetail.primaryTo === '/company' && s.company?.managed
                  ? '/company'
                  : '/dashboard'
          "
          @click="detailOpen = false"
          tag="router-link"
        >
          {{
            s.user?.is_admin
              ? '平台管理'
              : !s.user
                ? '登录后进入'
                : currentDetail.primaryTo === '/company' && s.company?.managed
                  ? s.billingLabel
                  : '进入工作台'
          }}
          <ArrowRight />
        </el-button>
      </div>
    </div>
  </el-dialog>
</template>

<style scoped>
.delivery {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: 20px;
}
.delivery b {
  display: flex;
  align-items: center;
  gap: 10px;
}

.delivery button {
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  justify-content: flex-start;
  text-align: left;
  border: 1px solid transparent;
  border-radius: 5px;
  gap: 16px;
  padding: 2.25em;
  color: var(--ink);
}
.delivery button:hover {
  border-color: var(--accent);
  background: white;
}
.delivery button svg {
  width: 36px;
  height: 36px;
  color: var(--accent);
}
.delivery strong {
  font-size: 1.3125em;
}
.delivery span {
  font-size: var(--site-action);
  line-height: 1.85;
  color: var(--copy);
  font-weight: 400;
}
.delivery b {
  margin-top: auto;
  padding-top: 12px;
  color: var(--accent);
  font-size: var(--site-action);
  font-weight: 500;
}
.detail-dialog {
  display: grid;
  gap: 16px;
}
.detail-dialog p {
  font-size: var(--site-small);
}
.detail-dialog .detail-kicker {
  color: var(--accent);
}
.detail-specs {
  line-height: 1.8;
}
.detail-code-bar,
.detail-actions {
  display: flex;
  align-items: center;
  justify-content: space-between;
  margin-bottom: 8px;
}
.detail-actions {
  justify-content: flex-end;
  margin: 6px 0 0;
  gap: 10px;
}

@media (min-width: 1440px) {
  .delivery button svg {
    width: 2.25em;
    height: 2.25em;
  }
  .delivery {
    gap: 1.5em;
  }
  .delivery button {
    gap: 1em;
  }
}
@media (max-width: 980px) {
  .delivery button {
    padding: 24px;
  }
}
@media (max-width: 760px) {
  .delivery {
    grid-template-columns: 100%;
    gap: 12px;
  }
  .delivery button {
    gap: 10px;
  }
}
</style>
