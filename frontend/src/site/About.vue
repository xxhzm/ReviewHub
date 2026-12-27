<script setup lang="ts">
import { ArrowRight, CodeXml, MessagesSquare, GitMerge } from '@lucide/vue';
import { publisher } from './catalog';

const roles = [
  {
    icon: CodeXml,
    title: '开发者',
    text: '推送代码后，按文件和行号查看评审意见。比如支付接口增加了重试逻辑，可以先确认同一笔订单会不会被重复扣款。',
    link: '查看评审示例',
    to: '/examples',
  },
  {
    icon: MessagesSquare,
    title: '代码复核人',
    text: '在拉取请求中查看代码质量、架构和测试方面的意见。对于需要业务判断的问题，可以结合测试结果给出复核结论。',
    link: '了解评审流程',
    to: '/workflow',
  },
  {
    icon: GitMerge,
    title: '仓库负责人',
    text: '为开发分支和发布分支设置不同的评审规则。合并前，核对当前提交、目标分支和复核记录，再到 Git 平台完成合并。',
    link: '了解分支策略',
    to: '/products?module=engine',
  },
];
</script>

<template>
  <div class="wrap inner about">
    <section class="sheet story">
      <div>
        <span class="eyebrow">{{ publisher }}</span>
        <h2>我们为什么做 ReviewHub</h2>
        <p>
          一次代码评审常常要经过几轮修改。开发者刚推送了新版本，复核人还在看上一版的评论。等到准备发布时，团队还得回头翻记录。之前提到的问题，究竟在哪次提交里解决了？
        </p>
        <p>
          无论是独立开发者还是团队，都可以在熟悉的 Git 工作流里找到答案。ReviewHub
          把评审意见、代码版本和人工复核记录关联起来。团队可以从一条意见回到对应的代码，查看后续修改，再决定能否合并。
        </p>
        <router-link class="more" to="/products">了解核心产品<ArrowRight /></router-link>
      </div>
      <img src="../assets/code-review.webp" width="1254" height="1254" alt="" />
    </section>

    <section class="sheet">
      <h2>一次评审中的三种角色</h2>
      <div class="roles">
        <article v-for="role in roles" :key="role.title">
          <h3><component :is="role.icon" aria-hidden="true" />{{ role.title }}</h3>
          <p>{{ role.text }}</p>
          <router-link class="more" :to="role.to">{{ role.link }}<ArrowRight /></router-link>
        </article>
      </div>
    </section>

    <section class="sheet principles">
      <div>
        <span class="eyebrow">产品理念</span>
        <h2>让开发者掌握评审的决定权</h2>
      </div>
      <div>
        <h3>AI 提供线索，人来判断</h3>
        <p>
          智能体可以发现可疑的代码和缺失的测试。遇到业务规则、兼容性取舍或例外情况时，复核人可以查看原始报告，记录判断依据。最终合并权限由
          Git 平台控制。
        </p>
        <h3>按需选择模型和部署方式</h3>
        <p>
          个人用户注册后就能接入仓库，可购买个人套餐、按量付费或自带密钥。企业可在团队空间管理成员和配额，也可以在自己的服务器上部署
          ReviewHub，配置自己的模型服务。选择外部模型时，评审所需的代码片段会发往该服务。
        </p>
        <router-link class="more" to="/deployment">对比部署方案<ArrowRight /></router-link>
      </div>
    </section>
  </div>
</template>

<style scoped>
.about {
  display: grid;
  gap: 24px;
}
.story,
.principles {
  display: grid;
  gap: 5%;
}
.story {
  grid-template-columns: 1.8fr 1fr;
  align-items: center;
}
.story img {
  width: min(100%, 312px);
  height: auto;
  justify-self: center;
}
.story p + p {
  margin-top: 14px;
}
.roles {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  margin-top: 28px;
}
.roles article {
  display: flex;
  flex-direction: column;
  align-items: flex-start;
}
.roles article + article {
  border-left: 1px solid var(--line);
  padding-left: clamp(20px, 3vw, 44px);
}
.roles article:not(:last-child) {
  padding-right: clamp(20px, 3vw, 44px);
}
.roles h3 {
  display: flex;
  align-items: center;
  gap: 12px;
}
.roles h3 svg {
  width: 36px;
  height: 36px;
  padding: 7px;
  border-radius: 9px;
  background: var(--pale);
  color: var(--accent);
}
.roles p {
  flex: 1;
  margin-top: 8px;
}
.principles {
  grid-template-columns: 1fr 1.8fr;
  background: linear-gradient(112deg, #e4eeff, #fff 62%);
}
.principles p + h3 {
  margin-top: 24px;
}
@media (max-width: 920px) {
  .story {
    grid-template-columns: 2fr 1fr;
  }
  .principles {
    grid-template-columns: 100%;
    gap: 10px;
  }
}
@media (max-width: 760px) {
  .about {
    gap: 16px;
  }
  .story,
  .roles {
    display: block;
  }
  .story img {
    display: none;
  }
  .roles {
    margin-top: 20px;
  }
  .roles article:not(:last-child) {
    padding-right: 0;
  }
  .roles article + article {
    padding: 22px 0 0;
    margin-top: 22px;
    border-top: 1px solid var(--line);
    border-left: none;
  }
  .about .more {
    margin-top: 16px;
  }
}
</style>
