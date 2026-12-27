<script setup lang="ts">
import { computed } from 'vue';
import { useRoute } from 'vue-router';
import { ArrowRight } from '@lucide/vue';
import { products } from './catalog';
const route = useRoute();
const item = computed(() => products.find((p) => p.key === route.query.module) ?? products[0]);

const guides = {
  engine: ['/workflow', '查看评审流程'],
  agents: ['/examples', '查看评审示例'],
  enterprise: ['/deployment', '对比交付方案'],
  bridge: ['/integrations', '选择 Git 平台'],
};
</script>
<template>
  <div class="wrap inner directory">
    <nav aria-label="产品模块">
      <router-link
        v-for="mod in products"
        :key="mod.key"
        :to="{ path: '/products', query: { module: mod.key } }"
        :aria-current="item === mod ? 'true' : 'false'"
      >
        <component :is="mod.icon" /><span
          >{{ mod.title }}<small>{{ mod.subtitle }}</small></span
        >
      </router-link>
    </nav>
    <article class="sheet" aria-live="polite">
      <span class="eyebrow">{{ item.kicker }}</span>
      <h2>{{ item.title }}</h2>
      <p>{{ item.description }}</p>
      <dl class="specs">
        <template v-for="spec in item.specs" :key="spec.label">
          <dt>{{ spec.label }}</dt>
          <dd>{{ spec.value }}</dd>
        </template>
      </dl>
      <router-link class="more" :to="guides[item.key][0]"
        >{{ guides[item.key][1] }}<ArrowRight
      /></router-link>
    </article>
  </div>
</template>
