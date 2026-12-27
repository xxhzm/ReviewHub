<script setup lang="ts">
import type { GitProvider } from '../api';
import { useStore } from '../store';
const s = useStore();
defineProps<{ profile: GitProvider; setup?: boolean }>();
const verification = { live: '已在隔离实例验证', contract: '契约验证，待实例实测', bridge: '只读镜像网桥' };
</script>
<template>
  <div class="provider-info" aria-live="polite">
    <div class="row">
      <b>{{ profile.label }}</b>
      <el-tag class="badge" :disable-transitions="true">API {{ profile.api }}</el-tag>
      <span>{{ verification[profile.verification] }}</span>
    </div>
    <p v-if="setup && profile.description">
      {{ profile.description.replace(/^契约验证，待实例实测。/, '') }}
    </p>
    <p>
      <template v-if="s.personal">个人空间 · 机器人授权 · </template>
      <template v-else
        >{{ profile.personal ? '个人或团队模式' : '仅团队模式' }} ·
        {{ profile.oauth ? '支持 OAuth' : '无 OAuth' }} ·
      </template>
      {{
        profile.pull_requests
          ? 'Commit、PR 和合并前评审'
          : '仅 Commit 评审，PR 和合并前策略不生效，不能申请例外'
      }}
      ·
      {{ profile.remote_status ? '远端回写以实际投递为准' : '仅本地报告，不回写评论或检查' }}
    </p>
    <p v-if="setup && !profile.strict">仅报告，未强制保护。接入后请核对仓库权限和钩子验签。</p>
    <template v-if="setup && profile.provider === 'generic'">
      <p>
        适用于 Gitee、Bitbucket、Azure DevOps、Codeup、CODING、Gogs 或任意 Git 镜像。Gogs
        也可选择独立入口直连。
      </p>
      <p>
        请管理员同步只读裸镜像，按 docs/git-platforms.md 配置仓库路径、回调地址和随机令牌，部署
        scripts/git-bridge.py 并允许网桥 HTTPS 根地址。不要填写托管平台地址或令牌。
      </p>
    </template>
    <p v-if="profile.provider === 'gogs'">
      使用 Gogs 根地址和有读取仓库、管理钩子权限的 Gogs 令牌直连，无需网桥。安装钩子后，通过真实 Push
      验证投递。
    </p>
    <p v-else-if="setup && profile.remote_status">
      使用部署允许的实例和专用机器人账号，需读取仓库、管理钩子、写评论与提交状态的权限。
    </p>
  </div>
</template>
<style scoped>
.provider-info {
  display: grid;
  gap: 6px;
  padding: 12px 14px;
  background: var(--canvas);
  border-radius: 8px;
  overflow-wrap: anywhere;
}
</style>
