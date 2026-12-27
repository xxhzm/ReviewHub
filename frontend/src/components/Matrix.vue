<script setup lang="ts">
import DataColumn from './DataColumn.vue';
import { ElTable } from 'element-plus';
import { computed, ref } from 'vue';
import { Plus, Trash2 } from '@lucide/vue';
import { label, type Row } from '../api';
import { emptyBinding, stages, type Binding } from '../policy';
const props = defineProps<{ rows: Binding[]; versions: Row[]; readonly?: boolean; commitOnly?: boolean }>();
const newId = ref('');
const available = computed(() =>
  props.versions.filter((v) => v.active && !props.rows.some((b) => b.agent_version_id === v.id)),
);
</script>
<template>
  <div class="stack">
    <div class="scroll">
      <el-table class="records" :data="rows">
        <DataColumn label="智能体版本" min-width="198" v-slot="{ row: b, $index }">
          <el-select
            :disabled="readonly"
            v-model="b.agent_version_id"
            :aria-label="'智能体版本 ' + ($index + 1)"
          >
            <el-option
              v-for="v in versions"
              :key="v.id"
              :value="v.id"
              :disabled="!v.active"
              :label="v.name + (v.active ? '' : '（已停用）')"
            />
          </el-select>
        </DataColumn>

        <DataColumn
          v-for="stage in commitOnly ? stages.slice(0, 1) : stages"
          :key="stage"
          :label="stage === 'commit' ? 'Commit' : stage === 'pr' ? 'PR' : '合并前'"
          min-width="124"
          v-slot="{ row: b }"
        >
          <el-select
            :disabled="readonly"
            v-model="b[stage]"
            :aria-label="(versions.find((v) => v.id === b.agent_version_id)?.name || '') + ' ' + label(stage)"
            :class="{ selected: b[stage] === 'required' }"
          >
            <el-option
              v-for="m in ['off', 'hint', 'manual', 'required']"
              :key="m"
              :value="m"
              :label="label(m)"
            />
          </el-select>
        </DataColumn>

        <DataColumn label="触发条件" min-width="180" v-slot="{ row: b }">
          <el-collapse class="disclosure"
            ><el-collapse-item name="details"
              ><template #title>
                {{
                  b.include.length || b.exclude.length || b.dependency_only || b.events?.length
                    ? '已限定'
                    : '所有变更'
                }}
              </template>
              <fieldset :disabled="readonly" class="stack">
                <div class="field">
                  包含路径
                  <el-select
                    :disabled="readonly"
                    multiple
                    filterable
                    allow-create
                    default-first-option
                    v-model="b.include"
                    placeholder="输入路径后回车"
                    aria-label="包含路径"
                  />
                </div>
                <div class="field">
                  排除路径
                  <el-select
                    :disabled="readonly"
                    multiple
                    filterable
                    allow-create
                    default-first-option
                    v-model="b.exclude"
                    placeholder="输入路径后回车"
                    aria-label="排除路径"
                  />
                </div>
                <div class="field">
                  事件
                  <el-select
                    :disabled="readonly"
                    multiple
                    v-model="b.events"
                    placeholder="全部"
                    aria-label="事件"
                  >
                    <el-option label="Push" value="push" />
                    <el-option v-if="!commitOnly" label="PR" value="pull" />
                  </el-select>
                </div>
                <el-checkbox v-model="b.dependency_only" :disabled="readonly"> 仅依赖变更</el-checkbox>
              </fieldset>
            </el-collapse-item></el-collapse
          >
        </DataColumn>

        <DataColumn v-if="!readonly" label="" min-width="60" v-slot="{ row: b, $index }">
          <el-button
            class="link"
            :aria-label="'移除第' + ($index + 1) + '行'"
            @click="rows.splice($index, 1)"
            link
            type="danger"
          >
            <Trash2 />
          </el-button>
        </DataColumn>
      </el-table>
    </div>
    <div v-if="available.length && !readonly" class="row">
      <el-select v-model="newId" aria-label="添加智能体版本">
        <el-option value="" label="选择已发布版本" />
        <el-option v-for="v in available" :value="v.id" :key="v.id" :label="v.name" />
      </el-select>
      <el-button
        :disabled="!newId"
        @click="
          rows.push(emptyBinding(newId));
          newId = '';
        "
      >
        <Plus />
        添加
      </el-button>
    </div>
    <p v-if="!rows.length">无智能体绑定，此范围不会执行评审。</p>
  </div>
</template>
