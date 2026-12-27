<script setup lang="ts">
import { computed } from 'vue';
import { useRoute } from 'vue-router';
import { ArrowRight, GitBranch, Network } from '@lucide/vue';
import { platforms } from './catalog';
import { useStore } from '../store';
const s = useStore();
const route = useRoute();
const platform = computed(() => platforms.find((p) => p.id === route.query.platform) ?? platforms[0]);
const local = computed(() => ['gogs', 'bridge'].includes(platform.value.id));
</script>
<template>
  <div class="wrap inner directory">
    <nav aria-label="选择 Git 平台">
      <router-link
        v-for="p in platforms"
        :key="p.id"
        :to="{ path: '/integrations', query: { platform: p.id } }"
        :aria-current="p === platform ? 'true' : 'false'"
      >
        <Network v-if="p.id === 'bridge'" /><GitBranch v-else />{{ p.name }}</router-link
      >
    </nav>
    <article class="sheet" aria-live="polite">
      <h2>{{ platform.name }} 接入指南</h2>
      <p>
        {{
          local
            ? '个人和团队空间均可接入，仅支持提交评审，报告保存在 ReviewHub，不向远端回写。'
            : '支持提交、' +
              (platform.id === 'gitlab' ? '合并请求' : '拉取请求') +
              '和合并前评审。可回写汇总评论与检查结果。'
        }}
      </p>
      <ol class="guide-steps">
        <li>
          <h3>准备访问权限</h3>
          <p>{{ platform.hint }}</p>
        </li>
        <li>
          <h3>选择仓库与策略</h3>
          <p>
            在工作台选择“接入仓库”，授权实例并验证仓库权限。{{
              local ? '开启至少一项提交评审规则。' : '选择评审模式，预览分支策略，确认后安装钩子。'
            }}
          </p>
        </li>
        <li>
          <h3>验证首次投递</h3>
          <p>
            {{
              platform.id === 'gogs'
                ? 'Gogs 不提供测试投递，请向测试仓库实际推送一次变更。'
                : platform.id === 'bridge'
                  ? '推送一次变更后，等待网桥同步目标分支。'
                  : '先在“钩子与事件”中测试投递，再推送一次代码变更。'
            }}核对验签时间，按提交 SHA 查询评审记录。
          </p>
        </li>
      </ol>
      <router-link class="more" :to="s.user?.is_admin ? s.landing : s.user ? '/connect' : '/login'"
        >{{ s.user?.is_admin ? '返回平台管理' : s.user ? '接入仓库' : '登录后接入仓库' }}<ArrowRight
      /></router-link>
    </article>
  </div>
</template>
