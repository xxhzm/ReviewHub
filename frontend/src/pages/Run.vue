<script setup lang="ts">
import DataColumn from '../components/DataColumn.vue';
import { ElTable } from 'element-plus';
import { ref } from 'vue';
import { useRoute, useRouter } from 'vue-router';
import { api, all, format, label, time, gitLink, useLoad, useAction } from '../api';
import { useStore } from '../store';
import Listing from '../components/Listing.vue';
import State from '../components/State.vue';
import Protection from '../components/Protection.vue';
import Badge from '../components/Badge.vue';
const s = useStore(),
  route = useRoute(),
  router = useRouter();
const related = ref(false);
const {
  data: r,
  error,
  loading,
  load,
} = useLoad(async () => {
  const row = await api('/runs/' + encodeURIComponent(String(route.params.id)));
  if (row.repo_id !== s.rid) {
    const id = row.snapshot.space_id;
    if (!s.spaces.some((a) => a.id === id)) throw new Error('请在对应空间打开报告。');
    await s.refresh(id, row.repo_id);
  }
  const gate =
    s.profile?.pull_requests && row.number && row.current
      ? await api('/repos/' + row.repo_id + '/pulls/' + row.number + '/gate').catch(() => null)
      : null;
  const mayApply =
    gate?.id === row.snapshot_id &&
    gate?.gate === 'BLOCKED' &&
    row.snapshot.policy?.exceptions &&
    s.repo?.mode === 'team' &&
    s.can('request');
  const author =
    mayApply &&
    (await all('/me/identities')).some(
      (i) => i.instance_id === s.repo?.instance_id && i.external_id === row.snapshot.author_id,
    );
  return { ...row, live: gate, author } as import('../api').Row;
}, 15000);
const { busy, act } = useAction(),
  request = ref(false),
  reason = ref(''),
  plan = ref('');
function retry() {
  const id = r.value?.id;
  act(
    async () => {
      await api('/runs/' + id + '/retry', 'POST', {});
      await router.push('/runs');
    },
    '已提交重评',
    '重评会使旧审批失效，确认对当前快照重新评审？',
  );
}
function apply() {
  const row = r.value!;
  act(
    async () => {
      await api('/repos/' + row.repo_id + '/pulls/' + row.number + '/exceptions', 'POST', {
        snapshot_id: row.snapshot_id,
        reason: reason.value,
        plan: plan.value,
      });
      await router.push('/exceptions');
    },
    '已申请例外',
    '申请仅适用于当前快照和失败集合，确认提交？',
  );
}
</script>
<template>
  <Teleport defer to="#actions"><router-link to="/runs">返回全部记录</router-link></Teleport>
  <State :error="error" :loading="loading" @retry="load()">
    <div v-if="r" class="stack">
      <el-card class="panel stack" shadow="never">
        <div class="bar">
          <h2>
            {{ r.agent_name }} · v{{ r.agent_version }}
            <Badge :value="r.decision" />
          </h2>
          <div class="row">
            <a v-if="gitLink(r, s.repo)" :href="gitLink(r, s.repo)" target="_blank" rel="noopener noreferrer">
              打开 Git {{ r.number ? '#' + r.number : '' }} ↗
            </a>
            <span v-else class="muted">未提供可访问的 Git 链接，请按 SHA 查询。</span>
            <el-button
              v-if="r.current && s.can('request') && s.repo?.status === 'active'"
              :disabled="busy"
              @click="retry"
            >
              重新评审
            </el-button>
            <el-button v-if="r.author" @click="request = true" type="primary">申请例外</el-button>
          </div>
        </div>
        <div class="row">
          <Badge :value="r.status" />
          {{ label(r.stage) }} · {{ s.personal ? '个人空间' : label(r.mode) }} · {{ time(r.created_at) }} ·
          {{ r.current ? '当前快照' : '历史快照' }}
        </div>
        <dl>
          <dt>仓库</dt>
          <dd>{{ s.repo?.path }}</dd>
          <dt>提交 SHA</dt>
          <dd class="mono">{{ r.sha }}</dd>
          <dt>事件 ID</dt>
          <dd>{{ r.delivery_id }}</dd>
          <dt>策略版本</dt>
          <dd>v{{ r.policy_version }}</dd>
          <dt>耗时</dt>
          <dd>{{ r.duration_ms ?? '—' }} ms</dd>
          <dt>令牌</dt>
          <dd>{{ r.usage?.total_tokens ?? '未报告' }}</dd>
          <dt>输入摘要</dt>
          <dd class="mono">{{ r.input_digest || '—' }}</dd>
        </dl>
        <template v-if="s.profile?.pull_requests && r.number">
          <div class="row">
            本地合并判断
            <Badge :value="r.current && r.live?.id === r.snapshot_id ? r.live.gate : 'PENDING'" />
            {{ r.snapshot.source }} → {{ r.snapshot.target_branch }}
          </div>
          <p v-if="!r.current || !r.live || r.live.verified === false || r.live.id !== r.snapshot_id">
            快照已过期或远端状态尚未核实。
          </p>
          <p v-if="!s.personal && r.live?.gate === 'BLOCKED' && !r.author">
            仅已绑定 Git 身份的团队 PR 作者可申请例外，需启用例外并具备申请权限。
          </p>
          <Protection />
        </template>
      </el-card>
      <el-card class="panel stack" shadow="never">
        <h2>原始报告</h2>
        <div>{{ r.summary || '尚无结论' }}</div>
        <h3>证据与定位</h3>
        <div class="scroll" v-if="r.evidence?.length">
          <el-table class="records" :data="r.evidence">
            <DataColumn label="来源" min-width="130" v-slot="{ row: e }">
              <div class="wrap">{{ e.source }}</div>
            </DataColumn>

            <DataColumn label="文件或条目" min-width="160" v-slot="{ row: e }">
              <div class="wrap">{{ e.file || e.entry }} {{ e.line ? '· 第 ' + e.line + ' 行' : '' }}</div>
            </DataColumn>

            <DataColumn label="原始明细" min-width="210" v-slot="{ row: e }">
              <div class="wrap">
                <el-collapse class="disclosure"
                  ><el-collapse-item name="details"
                    ><template #title>查看证据</template>
                    <pre>{{ format(e) }}</pre>
                  </el-collapse-item></el-collapse
                >
              </div>
            </DataColumn>
          </el-table>
        </div>
        <p v-else>未提供可定位的证据。</p>
        <h3>改进建议</h3>
        <ul v-if="r.recommendations?.length">
          <li v-for="(v, index) in r.recommendations" :key="index">{{ v }}</li>
        </ul>
        <p v-else>暂无建议。</p>
        <el-collapse class="disclosure"
          ><el-collapse-item name="details"
            ><template #title>快照与版本明细</template>
            <pre>{{ format(r.snapshot) }}</pre>
          </el-collapse-item></el-collapse
        >
        <div class="row" v-if="r.manual_review">
          人工复核
          <Badge :value="r.manual_review.status" />
          {{ r.manual_review.opinion }}
          <router-link to="/manual">查看复核事项</router-link>
        </div>
      </el-card>
      <el-card class="panel stack" shadow="never">
        <div class="bar">
          <h2>{{ s.profile?.remote_status ? '快照回写' : '本地报告' }}</h2>
          <router-link to="/writebacks">查看日志 →</router-link>
        </div>
        <div v-for="w in r.writebacks" :key="w.id" class="row">
          <Badge :value="!s.profile?.remote_status && w.status === 'SENT' ? 'LOCAL_ONLY' : w.status" />
          {{ w.target }} · v{{ w.version }}
          <template v-if="s.profile?.remote_status && w.status !== 'LOCAL_ONLY'">
            {{ w.purpose === 'pending' ? '等待检查' : label(w.purpose) }}
            {{ w.remote_id || '' }}
          </template>
          {{ w.last_error }}
        </div>
        <p v-if="!s.profile?.remote_status">仅本地报告，不向 Git 平台投递评论或检查。</p>
        <p v-else-if="!r.writebacks?.length">暂无回写记录。</p>
      </el-card>
      <el-card class="panel stack" shadow="never">
        <div class="bar">
          <h2>提交历史</h2>
          <el-button class="link" @click="related = !related" link type="primary">
            {{ related ? '收起' : '查看同 SHA 的评审' }}
          </el-button>
        </div>
        <Listing compact v-if="related" :path="s.base + '/runs'" :params="{ q: r.sha }" sort>
          <template #default="{ items }">
            <el-table class="records" :data="items" row-key="id">
              <DataColumn label="报告" min-width="155" v-slot="{ row: v }">
                <router-link :to="'/runs/' + v.id"> {{ v.agent_name }} · v{{ v.agent_version }} </router-link>
              </DataColumn>

              <DataColumn label="阶段" min-width="85" v-slot="{ row: v }">
                {{ label(v.stage) }} {{ v.number ? '#' + v.number : '' }}
              </DataColumn>

              <DataColumn label="快照" min-width="130" v-slot="{ row: v }">
                {{ v.current ? '当前' : '历史' }} · {{ v.snapshot_id.slice(0, 8) }}
              </DataColumn>

              <DataColumn label="原始结论" min-width="105" v-slot="{ row: v }">
                <Badge :value="v.decision" />
              </DataColumn>

              <DataColumn label="时间" min-width="158" v-slot="{ row: v }">
                {{ time(v.created_at) }}
              </DataColumn>
            </el-table>
          </template>
        </Listing>
      </el-card>
      <el-dialog v-model="request" title="申请一次性例外">
        <el-form class="stack" @submit.prevent="apply">
          <p>PR #{{ r.number }} · {{ r.snapshot.head }}</p>
          <label>
            申请原因
            <el-input required v-model="reason" type="textarea" :rows="3" />
          </label>
          <label>
            补救计划
            <el-input required v-model="plan" type="textarea" :rows="3" />
          </label>
          <el-button :disabled="busy" native-type="submit" type="primary">提交申请</el-button>
        </el-form>
      </el-dialog>
    </div>
  </State>
</template>
