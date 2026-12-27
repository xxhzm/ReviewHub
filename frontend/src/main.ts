import { createApp } from 'vue';
import { createPinia } from 'pinia';
import { createRouter, createWebHistory } from 'vue-router';
import {
  ElConfigProvider,
  ElAlert,
  ElAvatar,
  ElButton,
  ElCard,
  ElCheckbox,
  ElCheckboxGroup,
  ElCollapse,
  ElCollapseItem,
  ElDialog,
  ElDivider,
  ElEmpty,
  ElForm,
  ElInput,
  ElMenu,
  ElMenuItem,
  ElMenuItemGroup,
  ElOption,
  ElPagination,
  ElProgress,
  ElSelect,
  ElStep,
  ElSteps,
  ElTabs,
  ElTabPane,
  ElTag,
} from 'element-plus';
import { h } from 'vue';
import zhCn from 'element-plus/es/locale/lang/zh-cn';
import 'element-plus/dist/index.css';
import './style.css';
import App from './App.vue';
import Home from './pages/Home.vue';
import SiteLayout from './site/SiteLayout.vue';
import { sitePages } from './site/pages';
import Login from './pages/Login.vue';
import { pages } from './routes';
const router = createRouter({
  history: createWebHistory(),
  routes: [
    {
      path: '/',
      component: SiteLayout,
      meta: { public: true, site: true },
      children: [
        {
          path: '',
          component: Home,
          meta: { title: 'ReviewHub · 面向个人与团队的多智能体代码评审平台', home: true },
        },
        ...sitePages.map(({ path, component, ...meta }) => ({ path, component, meta })),
      ],
    },
    {
      path: '/login',
      component: Login,
      meta: { title: '登录', public: true, login: true },
    },
    ...pages.map((p) => ({ path: p.path, component: p.component, meta: p })),
    { path: '/:pathMatch(.*)*', redirect: '/' },
  ],
  scrollBehavior(to, from, savedPosition) {
    if (to.meta.site && savedPosition) return savedPosition;
    if (to.meta.site && to.path === from.path && to.fullPath !== from.fullPath && !to.hash && !from.hash) {
      const menu = document.querySelector('.directory nav');
      if (menu && menu.getBoundingClientRect().bottom > 64) return false;
    }
    if (to.hash) return { el: to.hash, behavior: 'smooth' };
    return { top: 0 };
  },
});
const app = createApp({
  render: () =>
    h(
      ElConfigProvider,
      { locale: zhCn, emptyValues: [null, undefined], button: { autoInsertSpace: false } },
      () => h(App),
    ),
});
app.use(createPinia()).use(router);
for (const component of [
  ElAlert,
  ElAvatar,
  ElButton,
  ElCard,
  ElCheckbox,
  ElCheckboxGroup,
  ElCollapse,
  ElCollapseItem,
  ElDialog,
  ElDivider,
  ElEmpty,
  ElForm,
  ElInput,
  ElMenu,
  ElMenuItem,
  ElMenuItemGroup,
  ElOption,
  ElPagination,
  ElProgress,
  ElSelect,
  ElStep,
  ElSteps,
  ElTabs,
  ElTabPane,
  ElTag,
])
  app.use(component);
app.mount('#app');
