<script setup lang="ts">
import DeliveryOptions from './DeliveryOptions.vue';
import { ArrowRight } from '@lucide/vue';
</script>
<template>
  <div class="wrap inner">
    <DeliveryOptions />
    <section class="sheet">
      <h2>如何选择部署方式</h2>
      <dl class="specs">
        <dt>个人开发</dt>
        <dd>
          注册后在个人空间接入仓库。使用自带模型无需充值，使用平台模型可购买个人套餐或按成功的评审项付费。
        </dd>
        <dt>团队协作</dt>
        <dd>
          创建团队并申请企业服务，由企业管理员分配成员席位和仓库配额。接入前核对团队可用的模型与用量限制。
        </dd>
        <dt>在内网运行</dt>
        <dd>
          选择私有化部署，准备 Docker Engine、Compose 和可访问的 Git
          实例。自行维护数据库、备份和服务升级。使用外部模型时，评审所需的代码片段仍会发往配置的模型地址。
        </dd>
        <dt>试跑一次评审</dt>
        <dd>在项目根目录运行本机演示脚本。使用测试仓库和模拟模型，验证投递与回写流程。请勿使用生产凭据。</dd>
      </dl>
      <router-link class="more" to="/integrations">查看仓库接入指南<ArrowRight /></router-link>
    </section>
  </div>
</template>
<style scoped>
.sheet {
  margin-top: 24px;
}
</style>
