<script setup lang="ts">
import DataColumn from '../components/DataColumn.vue';
import { ElTable } from 'element-plus';
import { ref } from 'vue';
import { api, label, time, useLoad, useAction, type Row } from '../api';
import { useStore } from '../store';
import ProviderInfo from '../components/ProviderInfo.vue';
import Checks from '../components/Checks.vue';
import Badge from '../components/Badge.vue';
import Listing from '../components/Listing.vue';
import State from '../components/State.vue';
const s = useStore(),
  tab = ref('deliveries'),
  remove = ref(false),
  test = ref<{ previous?: string; start: number }>();
const { data, error, loading, load } = useLoad(() => api(s.base + (s.can('connect') ? '/hook' : '')), 10000);
const { busy, act } = useAction();
function hook(action: string) {
  act(
    async () => {
      if (action === 'test') test.value = { previous: data.value?.verified_at, start: Date.now() };
      try {
        await api(s.base + '/hook/' + action, 'POST');
      } catch (e) {
        test.value = undefined;
        throw e;
      }
      await load();
      await s.refresh();
    },
    action === 'test' ? '已请求投递，等待新的验签记录' : '状态已更新',
    action === 'pause'
      ? s.profile?.remote_status
        ? '暂停后停止新增任务，现有必需检查可能一直等待。确认暂停？'
        : '暂停后停止新增评审，确认暂停？'
      : action === 'test'
        ? ''
        : '确认创建、复用或修复本系统的钩子？修复将恢复已暂停的订阅。',
  );
}
function change(body: Row, warning: string) {
  const version = data.value?.version;
  act(
    async () => {
      await api(s.base, 'PATCH', { version, confirm: true, ...body });
      remove.value = false;
      await load();
      await s.refresh();
    },
    '仓库设置已更新',
    warning,
  );
}
function retry(row: Row, refresh: () => void) {
  const dead = tab.value === 'dead-letters';
  act(
    async () => {
      await api(
        s.base + '/' + tab.value + '/' + row.id + (dead ? '/retry' : '/replay'),
        'POST',
        dead ? { attempt: row.attempt } : { replays: row.replays },
      );
      refresh();
    },
    '已重新排队',
    s.profile?.remote_status
      ? '重放可能触发重新评审和远端回写，确认继续？'
      : '重放可能触发重新评审，确认继续？',
  );
}
</script>
<template>
  <div class="stack">
    <el-card class="panel stack" shadow="never">
      <State :error="error" :loading="loading" @retry="load()">
        <template v-if="data">
          <div class="bar">
            <h2>
              {{ data.path }} · {{ s.personal ? '个人空间' : label(data.mode) }}
              <Badge :value="data.status" />
            </h2>
            <div class="row" v-if="s.can('connect') && data.status !== 'detached'">
              <el-button v-if="data.status === 'pending'" :disabled="busy" @click="hook('ensure')">
                安装钩子
              </el-button>
              <el-button v-if="data.status !== 'paused'" :disabled="busy" @click="hook('pause')">
                暂停接入
              </el-button>
              <el-button :disabled="busy" @click="hook('repair')">修复并重新检测</el-button>
              <el-button
                v-if="data.status === 'active' && s.profile?.provider !== 'gogs'"
                :disabled="busy"
                @click="hook('test')"
                type="primary"
              >
                测试投递
              </el-button>
            </div>
          </div>
          <ProviderInfo v-if="s.profile" :profile="s.profile" />
          <dl>
            <dt>远端钩子</dt>
            <dd>
              {{ data.remote_id || '尚未安装' }} · {{ s.profile?.pull_requests ? 'Push、PR、评论' : 'Push' }}
            </dd>
            <template v-if="data.endpoint">
              <dt>回调地址</dt>
              <dd class="mono">{{ data.endpoint }}</dd>
            </template>
            <dt>最后检测</dt>
            <dd>{{ time(data.checked_at) }}</dd>
            <dt>最后验签</dt>
            <dd>{{ time(data.verified_at) }}</dd>
            <dt>最后事件</dt>
            <dd>{{ time(data.last_event_at) }}</dd>
          </dl>
          <el-alert class="notice" v-if="test" :closable="false" show-icon type="info">
            {{
              data.verified_at && data.verified_at !== test.previous
                ? '已收到新的有效签名投递，请核对下方事件。'
                : Date.now() - test.start > 60000
                  ? '尚未收到新验签，请检查平台投递和回调网络。'
                  : '等待新验签，每 10 秒自动检查。'
            }}
          </el-alert>
          <Checks :data="data" :profile="s.profile" />
          <el-collapse v-if="s.profile?.remote_status" class="disclosure"
            ><el-collapse-item name="details"
              ><template #title>在 Git 平台检查保护配置</template>
              <p v-if="s.profile.provider === 'gitea'">
                Gitea
                的提交评论会降级为状态和报告链接。请检查目标分支的状态上下文、过期分支限制及管理员绕过权限。同一
                SHA 可能用于多个 PR。
              </p>
              <p v-else-if="s.profile.provider === 'gitlab'">
                GitLab
                请核验目标分支的流水线成功要求、外部状态关联的流水线、合并结果流水线或合并列车，以及成员的绕过权限。
              </p>
              <p v-else>请核对目标分支的必需检查、过期限制和绕过权限。同一提交可能用于多个 PR。</p>
              <p>
                当前上报 reviewhub/commit 和
                reviewhub/pr-编号。确认原生设置后，可通过“修复并重新检测”刷新探测。ReviewHub
                不会修改保护规则。
              </p>
            </el-collapse-item></el-collapse
          >
          <el-collapse v-if="s.can('owner')" class="disclosure"
            ><el-collapse-item name="details"
              ><template #title>模式与绑定设置</template>
              <div v-if="data.status !== 'detached'" class="row">
                <el-button
                  v-if="s.profile?.personal && !s.personal"
                  :disabled="busy"
                  @click="
                    change(
                      { mode: data.mode === 'personal' ? 'team' : 'personal' },
                      '模式变更会影响成员访问、既有审批和检查。个人模式仅保留已核验所有者访问，团队模式需要重新核对成员授权。确认切换？',
                    )
                  "
                >
                  切换为{{ data.mode === 'personal' ? '团队' : '个人' }}模式
                </el-button>
                <el-checkbox v-model="remove"> 同时删除本系统的远端钩子</el-checkbox>
                <el-button
                  :disabled="busy"
                  @click="
                    change(
                      { status: 'detached', delete_hook: remove },
                      (s.profile?.remote_status
                        ? '解除绑定会停止评审，遗留的必需检查可能阻止合并。'
                        : '解除绑定会停止评审。') +
                        (remove ? '还将删除本系统的远端钩子。' : '远端钩子将保留。') +
                        '确认解除？',
                    )
                  "
                  type="danger"
                >
                  解除绑定
                </el-button>
              </div>
              <el-button
                v-else
                :disabled="busy"
                @click="change({ status: 'pending' }, '恢复到待配置状态后，请重新安装钩子。确认恢复？')"
              >
                恢复绑定
              </el-button>
            </el-collapse-item></el-collapse
          >
        </template>
      </State>
    </el-card>
    <el-tabs v-model="tab" class="tabs">
      <el-tab-pane name="deliveries" label="事件投递" />
      <el-tab-pane v-if="s.can('manage')" name="dead-letters" label="死信队列" />
    </el-tabs>
    <Listing
      :key="tab"
      :path="s.base + '/' + tab"
      poll
      :search="tab === 'deliveries' ? '筛选事件类型' : ''"
      :hint="
        tab === 'deliveries'
          ? s.profile?.provider === 'gogs'
            ? '暂无投递，请向 Gogs 推送提交后核对验签时间。'
            : '暂无投递，请测试钩子或从 Git 平台推送提交。'
          : '没有重试耗尽的任务。'
      "
    >
      <template #default="{ items, refresh }">
        <el-table class="records" :data="items" row-key="id">
          <DataColumn label="时间 / 事件" min-width="155" v-slot="{ row: d }">
            {{ time(d.created_at || d.updated_at) }}
            <p>{{ label(d.kind) }} · {{ d.id.slice(0, 8) }}</p>
          </DataColumn>

          <template v-if="tab === 'deliveries'">
            <DataColumn label="验签 / 接收" min-width="130" v-slot="{ row: d }">
              {{ d.verified ? '已验签' : '未通过' }} / {{ d.accepted ? '已接收' : '已跳过' }}
            </DataColumn>

            <DataColumn label="重复 / 重放" min-width="130" v-slot="{ row: d }">
              {{ d.duplicates }} / {{ d.replays }}
            </DataColumn>

            <DataColumn label="任务" min-width="130" v-slot="{ row: d }">
              <Badge :value="d.job_status" />
              <div class="mono" :title="d.job_id">{{ d.job_id?.slice(0, 8) }}</div>
            </DataColumn>
          </template>

          <DataColumn v-else label="尝试 / 追踪 ID" min-width="165" v-slot="{ row: d }">
            {{ d.attempt }} · {{ d.trace_id }}
          </DataColumn>

          <DataColumn label="原因" min-width="175" v-slot="{ row: d }">
            <div class="wrap">{{ d.reason || d.last_error || '—' }}</div>
          </DataColumn>

          <DataColumn label="操作" min-width="100" v-slot="{ row: d }">
            <el-button
              class="link"
              :disabled="busy"
              v-if="
                data?.status === 'active' &&
                (tab === 'dead-letters' ||
                  (s.can('connect') &&
                    d.verified &&
                    d.accepted &&
                    ['pull', 'push', 'merged', 'closed'].includes(d.kind) &&
                    ['done', 'dead'].includes(d.job_status)))
              "
              @click="retry(d, refresh)"
              link
              type="primary"
            >
              重放 </el-button
            ><span v-else>—</span>
          </DataColumn>
        </el-table>
      </template>
    </Listing>
  </div>
</template>
