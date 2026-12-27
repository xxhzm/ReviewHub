<script setup lang="ts">
import { nextTick, ref, watch } from 'vue';
import { useRoute } from 'vue-router';
import { Menu, X, ArrowRight, ChevronRight } from '@lucide/vue';
import { useStore } from '../store';
import { products, publisher } from './catalog';
import './site.css';
const route = useRoute();
const s = useStore();
const mobileMenu = ref(false);
const menuButton = ref<import('element-plus').ButtonInstance>();
async function toggleMenu() {
  mobileMenu.value = !mobileMenu.value;
  if (mobileMenu.value) {
    await nextTick();
    document.querySelector<HTMLAnchorElement>('#site-links a')?.focus();
  }
}
function closeMenu() {
  if (mobileMenu.value) {
    mobileMenu.value = false;
    menuButton.value?.ref?.focus();
  }
}

watch(
  () => route.path,
  () => {
    mobileMenu.value = false;
  },
);
</script>
<template>
  <div id="top" class="home" @keydown.esc="closeMenu">
    <a class="skip" href="#overview">跳到主要内容</a>
    <header class="site-header">
      <div class="wrap masthead">
        <router-link to="/" class="brand" @click="mobileMenu = false"
          ><img src="/brand.svg" alt="" />ReviewHub</router-link
        >
        <nav id="site-links" :class="{ open: mobileMenu }" aria-label="官网导航">
          <router-link to="/" @click="mobileMenu = false">首页</router-link>
          <router-link to="/about" @click="mobileMenu = false">关于我们</router-link>
        </nav>
        <div class="entries">
          <router-link v-if="!s.user" to="/login">登录</router-link>
          <el-button
            tag="router-link"
            type="primary"
            class="cta"
            :to="s.user ? s.landing : '/login?mode=register'"
            >{{ s.user?.is_admin ? '平台管理' : s.user ? '进入工作台' : '立即体验' }}</el-button
          >
        </div>
        <el-button
          ref="menuButton"
          class="icon menu-toggle"
          aria-controls="site-links"
          :aria-label="mobileMenu ? '关闭导航' : '展开导航'"
          :aria-expanded="mobileMenu"
          @click="toggleMenu"
          link
        >
          <X v-if="mobileMenu" /><Menu v-else />
        </el-button>
      </div>
    </header>
    <main tabindex="-1" id="overview" @click="mobileMenu = false">
      <div v-if="route.meta.intro" class="page-hero">
        <div class="wrap">
          <nav aria-label="面包屑">
            <router-link to="/">首页</router-link><ChevronRight />{{ route.meta.title }}
          </nav>
          <h1>{{ route.meta.title }}</h1>
          <p>{{ route.meta.intro }}</p>
          <div class="emblem" aria-hidden="true"><component :is="route.meta.icon" /></div>
        </div>
      </div>
      <router-view />
    </main>
    <footer class="site-footer">
      <div class="wrap footer-top">
        <div class="footer-mission">
          <router-link class="brand" to="/">
            <img src="/brand.svg" alt="" />
            <strong>ReviewHub</strong>
          </router-link>

          <p>{{ publisher }}旗下产品</p>
          <router-link class="about-link" to="/about">了解我们 <ArrowRight /></router-link>
        </div>
        <div class="footer-col">
          <h4>产品与技术</h4>
          <router-link
            v-for="item in products"
            :key="item.key"
            :to="{ path: '/products', query: { module: item.key } }"
            >{{ item.title }}</router-link
          >
        </div>
        <div class="footer-col">
          <h4>使用指南</h4>
          <router-link to="/examples">查看评审示例</router-link>
          <router-link to="/workflow">了解评审流程</router-link>
          <router-link to="/integrations">Git 接入指南</router-link>
          <router-link to="/deployment">对比部署方案</router-link>
        </div>
        <div class="footer-col">
          <h4>服务与支持</h4>
          <router-link to="/faq">帮助中心</router-link>
          <router-link :to="s.user ? s.landing : '/login'">{{
            s.user?.is_admin ? '平台管理' : '评审工作台'
          }}</router-link>
          <router-link v-if="s.company?.managed" to="/company">{{ s.billingLabel }}</router-link>
          <router-link v-if="s.user?.is_admin" to="/system/saas">SaaS 管理</router-link>
          <router-link v-if="!s.user" to="/login?mode=register">注册账号</router-link>
        </div>
      </div>
      <div class="wrap footer-bottom">
        <span>© {{ new Date().getFullYear() }} {{ publisher }}</span>
        <span class="mono">COMMIT · PULL REQUEST · PRE-MERGE</span>
      </div>
    </footer>
  </div>
</template>

<style scoped>
.site-header {
  position: sticky;
  top: 0;
  z-index: 10;
  background: white;
  height: var(--nav-height);
  padding: 0;
  border: none;
  display: block;
  font-size: var(--site-small);
}
.masthead,
.entries,
.site-header nav {
  display: flex;
  align-items: center;
  height: 100%;
}
.masthead {
  gap: clamp(28px, 4vw, 64px);
}
.brand img {
  width: 1.62em;
}
.masthead .brand {
  gap: 8px;
}
.site-header nav {
  gap: clamp(18px, 2.4vw, 36px);
}
.site-header nav a {
  align-items: center;
  padding: 0;
  margin: 0;
  height: 100%;
  border-radius: 0;
  color: var(--ink);
}
.site-header a:not(.cta):hover,
.site-header a[aria-current] {
  color: var(--accent);
  background: transparent;
}
.entries {
  gap: 24px;
  margin-left: auto;
}
.site-header .menu-toggle {
  display: none;
}
.entries .cta {
  width: 8em;
  height: 100%;
  border-radius: 0;
  font-size: var(--site-small);
}
.site-footer {
  background: #172851;
  color: #becbea;
  font-size: var(--site-small);
}
.footer-top {
  display: grid;
  grid-template-columns: 1.5fr 1fr 0.9fr 1.2fr;
  gap: 4%;
  padding: 58px 0;
}
.footer-mission .brand,
.footer-col h4 {
  color: white;
  margin: 0 0 12px;
}
.footer-mission p {
  color: inherit;
  font-size: var(--site-small);
  max-width: 20em;
}
.footer-col {
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  gap: 8px;
}
.footer-col a {
  font: inherit;
  color: inherit;
  background: none;
  padding: 0;
  min-height: auto;
  border: none;
}
.footer-col a:hover {
  background: none;
  color: white;
}
.footer-bottom {
  display: flex;
  justify-content: space-between;
  border-top: 1px solid #ffffff26;
  padding-block: 24px;
  font-size: var(--site-caption);
}

@media (min-width: 1440px) {
  .footer-top {
    padding-block: 4em;
  }
}
@media (max-width: 1100px) {
  .entries {
    gap: 16px;
  }
}
@media (max-width: 600px) {
  .site-header .menu-toggle {
    display: flex;
    min-width: 32px;
    min-height: 40px;
  }
  .menu-toggle svg {
    width: 22px;
    height: 22px;
  }
  .site-header nav {
    display: none;
  }
  .site-header nav.open {
    position: absolute;
    display: grid;
    grid-template-columns: 1fr 1fr;
    left: 0;
    right: 0;
    top: 100%;
    height: auto;
    background: white;
    padding: 12px 4% 22px;
    gap: 0;
    box-shadow: 0 12px 20px #16346014;
  }
  .site-header nav a {
    padding: 12px;
    justify-content: center;
  }
}
@media (max-width: 1060px) {
  .footer-top {
    grid-template-columns: 1fr 1fr;
    gap: 32px;
  }
}
@media (max-width: 760px) {
  .masthead,
  .entries {
    gap: 12px;
  }
  .masthead .brand {
    font-size: 18px;
    gap: 6px;
  }
  .brand img {
    width: 29px;
  }
  .entries .cta {
    width: auto;
    padding-inline: 12px;
    height: 34px;
    border-radius: 3px;
    font-size: 13px;
  }
  .footer-mission,
  .footer-col:last-child {
    grid-column: 1/-1;
  }
  .footer-top {
    padding: 36px 0;
    gap: 24px 12px;
    font-size: 13px;
  }
  .footer-bottom .mono {
    display: none;
  }
}
@media (max-width: 400px) {
  .masthead {
    width: 94%;
    gap: 6px;
  }
  .entries {
    gap: 8px;
  }
  .entries .cta {
    padding-inline: 8px;
  }
}
@media (max-width: 360px) {
  .entries a:first-child:not(.cta) {
    font-size: 12px;
  }
  .masthead .brand {
    font-size: 16px;
  }
  .masthead .brand img {
    width: 24px;
  }
}

.site-header nav a[aria-current='page'] {
  box-shadow: inset 0 -3px var(--accent);
}
.site-header nav a,
.entries a {
  white-space: nowrap;
  justify-content: center;
}
.site-header .brand {
  flex-shrink: 0;
}
.about-link {
  color: #cbdcff;
  display: inline-flex;
  align-items: center;
  gap: 8px;
  margin-top: 14px;
}
.about-link:hover {
  color: white;
}
.page-hero {
  overflow: hidden;
  background: linear-gradient(116deg, #f4f8ff, #e0eaff 76%, #edf4ff);
}
.page-hero .wrap {
  position: relative;
  padding-block: 30px 50px;
  isolation: isolate;
}
.page-hero nav {
  display: flex;
  align-items: center;
  gap: 6px;
  font-size: 14px;
  color: var(--quiet);
}
.page-hero nav a {
  color: inherit;
}
.page-hero nav a:hover {
  color: var(--accent);
}
.page-hero nav svg {
  width: 14px;
}
.page-hero h1 {
  font-size: 36px;
  font-weight: 550;
  margin: 32px 0 12px;
}
.page-hero p {
  max-width: min(68%, 40em);
}
.emblem {
  position: absolute;
  right: 12%;
  top: 50%;
  transform: translateY(-50%) rotate(-10deg) skewY(4deg);
  width: 138px;
  aspect-ratio: 1;
  border-radius: 30px;
  background: linear-gradient(140deg, #badeff, #4885ff 48%, #174fe3);
  display: grid;
  place-items: center;
  box-shadow:
    inset 2px 2px 3px white,
    inset -3px -5px 9px #bcd8ff,
    7px 8px 0 #7caff8,
    12px 18px 32px #386adc47;
  z-index: -1;
}
.emblem svg {
  width: 58%;
  height: 58%;
  color: white;
  filter: drop-shadow(1px 4px 3px #073cae55);
  stroke-width: 1.4;
}
.emblem:before,
.emblem:after {
  content: '';
  position: absolute;
  top: -10%;
  left: -52%;
  width: 32%;
  aspect-ratio: 1;
  border-radius: 24%;
  border: 1px solid #a9caff;
  transform: rotate(-8deg);
  background: linear-gradient(135deg, #fff, #95c1ff9c);
  box-shadow:
    inset 2px 2px 4px white,
    3px 5px 0 #b2d4ff,
    0 9px 24px #2461da1c;
}
.emblem:after {
  top: auto;
  left: auto;
  bottom: -8%;
  right: -48%;
  width: 23%;
  transform: rotate(25deg);
}
.page-hero .wrap:after {
  content: '';
  position: absolute;
  z-index: -2;
  inset: 0 -10% 0 50%;
  background:
    linear-gradient(#88aefe55 1px, transparent 1px), linear-gradient(90deg, #88aefe55 1px, transparent 1px);
  background-size: 36px 36px;
  transform: skewX(-24deg);
  mask-image: radial-gradient(ellipse, #000, transparent 73%);
}
@media (max-width: 600px) {
  .site-header nav a[aria-current='page'] {
    background: var(--pale);
    box-shadow: none;
  }
}
@media (max-width: 1060px) {
  .emblem {
    width: 100px;
    right: 9%;
  }
}
@media (max-width: 760px) {
  .page-hero .wrap {
    padding-block: 20px 30px;
  }
  .page-hero h1 {
    font-size: 27px;
    margin: 22px 0 12px;
  }
  .page-hero p {
    max-width: 100%;
  }
  .emblem {
    width: 54px;
    border-radius: 13px;
    right: 9%;
    top: 46px;
    box-shadow:
      inset 1px 1px 3px white,
      3px 4px 0 #7caff8;
  }
  .page-hero .wrap:after {
    inset: 0 -10% 40% 40%;
  }
}
</style>
