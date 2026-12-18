import React from 'react';
import { renderToString } from 'react-dom/server';
import { App } from './App';
import { ALL_ROUTES_DATA } from './allRoutes';
import { BLOG_POSTS, BLOG_SECTIONS } from './generated/blogData';

export function renderRoute(routePath: string): string {
  return renderToString(<App initialPath={routePath} />);
}

export { ALL_ROUTES_DATA as ROUTES_DATA, BLOG_POSTS, BLOG_SECTIONS };
