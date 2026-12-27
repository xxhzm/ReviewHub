<script setup lang="ts">
import { computed, ref } from 'vue';
import { Bot, GitBranch, Layers, ShieldCheck, ChevronRight, ArrowRight } from '@lucide/vue';
import { useStore } from '../store';
import { products, platforms, publisher } from '../site/catalog';
import StageDemo from '../site/StageDemo.vue';
import DeliveryOptions from '../site/DeliveryOptions.vue';
import Questions from '../site/Questions.vue';
const s = useStore();
const features = [
  { icon: GitBranch, title: '多平台接入', text: '支持 GitHub、GitLab 等', href: '/integrations' },
  { icon: Bot, title: '多智能体协作', text: '从六个维度检查代码', href: '/products?module=agents' },
  { icon: Layers, title: '三阶段评审', text: '覆盖提交、PR 与合并前', href: '/workflow' },
  { icon: ShieldCheck, title: '私有化部署', text: '自主管理服务与数据', href: '/deployment' },
];

const productIndex = ref(0);
const product = computed(() => products[productIndex.value]);
</script>
<template>
  <div class="intro">
    <div class="wrap">
      <section class="hero">
        <div class="pitch">
          <router-link class="lead" to="/about">{{ publisher }}旗下产品</router-link>
          <h1>AI 代码评审平台<span>可私有部署</span></h1>
          <p class="description">
            接入个人或团队的 Git
            仓库，让多个智能体一起检查代码质量、架构规范和测试覆盖情况。评审意见直接写回拉取请求，开发者可以在原来的页面定位问题、跟进修改。
          </p>
          <div class="hero-actions">
            <el-button
              tag="router-link"
              type="primary"
              class="cta"
              :to="s.user ? s.landing : '/login?mode=register'"
              >{{ s.user?.is_admin ? '平台管理' : s.user ? '进入工作台' : '立即体验' }}</el-button
            >
            <el-button tag="router-link" class="cta secondary" to="/examples">查看评审示例</el-button>
          </div>
        </div>
        <img
          class="hero-art"
          width="1254"
          height="1254"
          src="../assets/code-review.webp"
          alt=""
          fetchpriority="high"
        />
      </section>
      <div class="features">
        <router-link v-for="feature in features" :key="feature.title" :to="feature.href">
          <span class="glass" aria-hidden="true"><component :is="feature.icon" /></span>
          <div>
            <strong>{{ feature.title }}</strong><small>{{ feature.text }}</small>
          </div>
        </router-link>
      </div>
    </div>
  </div>

  <section id="examples" class="section wrap">
    <h2>一次代码变更，三个评审阶段</h2>
    <p class="subtitle">以重复扣款为例，查看每个阶段的评审反馈。</p>
    <StageDemo />
  </section>

  <section id="products" class="section white">
    <div class="wrap" id="technology">
      <h2>核心产品</h2>
      <p class="subtitle">按仓库设置评审策略，为每项检查选择智能体和模型。</p>
      <div class="products">
        <div role="group" class="choices" aria-label="查看产品">
          <el-button
            v-for="(item, i) in products"
            :key="item.key"
            :aria-pressed="productIndex === i"
            @click="productIndex = i"
          >
            <component :is="item.icon" /><span
              >{{ item.title }}<small>{{ item.subtitle }}</small></span
            >
          </el-button>
        </div>
        <article aria-live="polite">
          <span class="eyebrow">{{ product.kicker }}</span>
          <h3>{{ product.title }}</h3>
          <p>{{ product.description }}</p>
          <div class="labels">
            <span v-for="item in product.items" :key="item">{{ item }}</span>
          </div>
          <router-link class="more" :to="{ path: '/products', query: { module: product.key } }"
            >了解更多<ArrowRight
          /></router-link>
          <component class="watermark" :is="product.icon" aria-hidden="true" />
        </article>
      </div>
    </div>
  </section>
  <section class="section wrap" id="loop">
    <h2>评审流程</h2>
    <p class="subtitle">从收到 Git 事件到反馈评审意见，每一步都能在工作台追踪。</p>
    <div class="flow">
      <div
        v-for="(step, i) in [
          '接收 Git 事件',
          '匹配分支策略',
          '智能体并行评审',
          '汇总评审结果',
          '回写或人工复核',
        ]"
        :key="step"
      >
        <span>0{{ i + 1 }}</span
        >{{ step }}<ChevronRight v-if="i !== 4" />
      </div>
    </div>
  </section>
  <section class="section white" id="connect">
    <div class="wrap split">
      <div>
        <h2>接入现有 Git 仓库</h2>
        <p>
          选择 Git 平台，验证机器人权限并安装 Webhook。Gogs 和通用 Git 网桥支持提交评审，报告保存在工作台。
        </p>
        <router-link class="more" to="/integrations">查看接入方式<ArrowRight /></router-link>
      </div>
      <div class="platforms">
        <router-link
          v-for="platform in platforms"
          :key="platform.id"
          :to="{ path: '/integrations', query: { platform: platform.id } }"
        >
          <strong>{{ platform.name }}</strong><small>{{ platform.summary }}</small>
        </router-link>
      </div>
    </div>
  </section>
  <section class="section wrap" id="delivery">
    <h2>交付与部署</h2>
    <p class="subtitle">可以先在本机体验，再根据项目需求选择部署方式。</p>
    <DeliveryOptions />
  </section>
  <section class="section white" id="faq">
    <div class="wrap">
      <h2>常见问题</h2>
      <Questions /><router-link class="more" to="/faq">查看全部问题<ArrowRight /></router-link>
    </div>
  </section>
</template>

<style scoped>
.intro {
  background:
    linear-gradient(0deg, var(--surface), transparent 33%), linear-gradient(105deg, #f6f8fd, #e2eafa);
}
.hero {
  display: grid;
  grid-template-columns: 1fr 48%;
  align-items: center;
  min-height: clamp(460px, 33vw, 540px);
  padding: 20px 0 8px;
}
.hero-art {
  display: block;
  width: min(100%, 500px);
  height: auto;
  justify-self: center;
  filter: drop-shadow(0 22px 20px #4273d316);
}
.hero .lead {
  font-size: 16px;
  letter-spacing: 0.025em;
  color: #687da6;
  line-height: 1.5;
  font-weight: 400;
}
.hero h1 {
  display: flex;
  gap: 18px;
  align-items: center;
  font-size: clamp(36px, 3.5vw, 48px);
  line-height: 1.18;
  margin: 12px 0 20px;
  letter-spacing: 0;
  font-weight: 600;
}
.hero h1 span {
  border-radius: 2px;
  padding: 5px 11px;
  color: white;
  background: var(--accent);
  font-size: var(--site-small);
  font-weight: 400;
  line-height: 1.5;
}
.hero .description {
  max-width: 600px;
  line-height: 1.75;
  text-wrap: pretty;
}
.hero-actions {
  display: flex;
  gap: 16px;
  margin-top: 2.375em;
}
.hero-actions .secondary {
  background: #ffffffbf;
  color: var(--accent);
}
.hero-actions .secondary:hover {
  background: white;
}
.features {
  display: grid;
  grid-template-columns: repeat(4, minmax(0, 1fr));
  background: #ffffffb8;
  border-radius: 5px;
}
.features a {
  display: flex;
  align-items: center;
  justify-content: center;
  gap: 18px;
  padding: 2em 8px;
  color: var(--ink);
}
.features a:hover {
  background: #fff;
  color: var(--accent);
}
.glass {
  position: relative;
  isolation: isolate;
  font-size: var(--site-font);
  width: 3.5em;
  height: 3.75em;
  flex: none;
  display: grid;
  place-items: center;
  transition: transform 0.2s;
}
.features a:hover .glass {
  transform: translateY(-3px);
}
.glass:before,
.glass:after {
  content: '';
  position: absolute;
  z-index: -1;
  width: 2.75em;
  height: 2.5625em;
  border-radius: 11px;
  transform: skewY(-8deg);
  background: linear-gradient(135deg, #fbffff, #bbd6ff);
  border: 1px solid #abcdf5;
  box-shadow:
    inset 2px 2px 3px white,
    2px 3px 0 #9dbde6;
}
.glass:before {
  top: 3px;
  right: 0;
}
.glass:after {
  left: 1px;
  top: 0.6875em;
  background: linear-gradient(145deg, #eefaffd9, #72acff91);
  box-shadow:
    inset 2px 2px 3px #fff,
    2px 2px 0 #a1c7fe,
    0 6px 9px #205dec23;
}
.features a:nth-child(even) .glass:after,
.features a:nth-child(even) .glass:before {
  border-radius: 50%;
}
.glass svg {
  width: 2.25em;
  height: 2.25em;
  transform: translate(0.25em, 0.5625em);
  padding: 0.375em;
  border-radius: 11px;
  color: #fff;
  background: linear-gradient(155deg, #83caff, #326aff 66%, #184cce);
  box-shadow:
    inset 1px 1px 2px #c4e9ff,
    1px 2px 2px #2561c499,
    0 6px 6px #548df63d;
  stroke-width: 2;
}
#technology {
  scroll-margin-top: var(--nav-height);
}
#examples {
  position: relative;
  isolation: isolate;
}
#examples:before {
  content: '';
  position: absolute;
  left: 0;
  top: 45px;
  width: 170px;
  height: 170px;
  pointer-events: none;
  background: radial-gradient(#bad1ff 1px, transparent 1.5px) 0 0/17px 17px;
  mask-image: radial-gradient(#000, transparent 72%);
  z-index: -1;
}
.products {
  display: grid;
  grid-template-columns: 30% 1fr;
  gap: 24px;
}
.products .choices {
  grid-template-columns: 1fr;
}
.products button:not(.link) {
  height: auto;
  min-height: 5.375em;
  text-align: left;
  justify-content: flex-start;
  padding: 16px 8%;
  gap: 18px;
  font-weight: 600;
}
.products button svg {
  width: 23px;
  height: 23px;
}
.products article {
  position: relative;
  background: var(--surface);
  padding: 2.875em 29% 2.875em 7%;
  border-radius: 5px;
  min-height: 23.125em;
}
.watermark {
  position: absolute;
  right: 6%;
  top: 50%;
  transform: translateY(-50%);
  width: 18%;
  height: auto;
  stroke-width: 1.25;
  color: #5586ff;
  fill: #e2eeff;
  filter: drop-shadow(0 10px 0 #c1d6ff);
}
.labels {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  margin: 20px 0;
}
.labels span {
  background: white;
  color: var(--accent);
  font-size: var(--site-caption);
  padding: 4px 12px;
}
.flow {
  display: grid;
  grid-template-columns: repeat(5, 1fr);
  gap: 3%;
}
.flow div {
  position: relative;
  text-align: center;
  background: white;
  padding: 1.75em 8px;
  border-radius: 4px;
  font-weight: 600;
}
.flow span {
  display: block;
  font-size: 1.375em;
  color: var(--accent);
  margin-bottom: 5px;
}
.flow svg {
  position: absolute;
  top: 45%;
  left: 105%;
  color: #8faee3;
  width: 22px;
  height: 22px;
}
#connect h2 {
  text-align: left;
}
#connect .more {
  margin-top: 24px;
}
.platforms a {
  color: var(--ink);
}
.platforms a:hover {
  color: var(--accent);
  background: var(--pale);
}
.platforms {
  display: grid;
  grid-template-columns: 1fr 1fr;
  gap: 12px;
}
.platforms a {
  padding: 1.125em 1.5em;
  background: var(--surface);
  border-radius: 4px;
}
#faq h2 {
  margin-bottom: 36px;
}

@media (min-width: 1440px) {
  .pitch {
    padding-left: clamp(0px, 12vw - 172px, 96px);
  }
  .hero h1 {
    gap: 0.36em;
  }
  .hero h1 span {
    padding: 0.32em 0.7em;
  }
  .features a {
    gap: 1.35em;
  }
  .products {
    gap: 1.5em;
  }
  .products article p {
    max-width: 36em;
    text-wrap: pretty;
  }
}
@media (max-width: 1100px) {
  .features a {
    gap: 10px;
  }
  .glass {
    transform: scale(0.85);
  }
  .hero .description {
    font-size: 15px;
  }
}
@media (max-width: 980px) {
  .features {
    grid-template-columns: 1fr 1fr;
  }
  .features a {
    padding: 18px 10% 18px 18%;
    justify-content: flex-start;
  }
  .hero {
    min-height: 440px;
  }
  .hero h1 {
    font-size: 32px;
    gap: 12px;
  }
  .hero h1 span {
    font-size: 13px;
    padding: 4px 7px;
  }
  .hero .lead {
    font-size: 14px;
  }
  .products article {
    padding: 32px;
  }
  .watermark {
    display: none;
  }
  .flow svg {
    left: 102%;
  }
}
@media (max-width: 760px) {
  .hero {
    grid-template-columns: 100%;
    text-align: center;
    padding: 40px 0 6px;
  }
  .hero h1,
  .hero-actions {
    justify-content: center;
  }
  .hero h1 {
    font-size: clamp(26px, 7.4vw, 36px);
    margin: 5px 0 16px;
    gap: 10px;
  }
  .hero .description {
    margin: auto;
    font-size: 14px;
    text-align: justify;
  }
  .hero-actions {
    margin-top: 23px;
    gap: 12px;
  }
  .hero-actions .cta {
    width: 140px;
    height: 42px;
    font-size: 14px;
  }
  .hero-art {
    width: min(65vw, 300px);
    justify-self: center;
    margin-top: 12px;
  }
  .features {
    padding: 10px 0;
    row-gap: 6px;
  }
  .features a {
    padding: 6px;
    justify-content: center;
    flex-direction: column;
    text-align: center;
    gap: 4px;
    font-size: 14px;
  }
  .features small {
    font-size: 11px;
    margin-top: 2px;
  }
  .glass {
    zoom: 0.76;
    transform: none;
  }
  .products,
  .flow {
    grid-template-columns: 100%;
    gap: 24px;
  }
  .products {
    gap: 8px;
  }
  .products .choices {
    grid-template-columns: 1fr 1fr;
  }
  .products button:not(.link) {
    min-height: 50px;
    flex-direction: row;
    justify-content: center;
    gap: 8px;
    padding: 8px;
  }
  .products button svg {
    width: 17px;
    height: 17px;
  }
  .products small {
    display: none;
  }
  .products article {
    padding: 24px;
    min-height: 0;
  }
  .labels span {
    font-size: 12px;
    padding: 3px 8px;
  }
  .flow div {
    padding: 14px;
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 14px;
  }
  .flow span {
    margin: 0;
    font-size: 17px;
  }
  .flow svg {
    top: 100%;
    left: calc(50% - 11px);
    transform: rotate(90deg);
  }
  .platforms a {
    padding: 12px;
  }
  .platforms small {
    font-size: 12px;
  }
}
@media (max-width: 400px) {
  .hero h1 span {
    font-size: 12px;
  }
}
@media (max-width: 360px) {
  .hero h1 {
    font-size: 24px;
  }
}

.hero .lead:hover {
  color: var(--accent);
}
#faq .more {
  display: flex;
  width: fit-content;
  margin: 28px auto 0;
}
</style>
